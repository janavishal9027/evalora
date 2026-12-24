#![allow(clippy::unwrap_used)]

mod common;

use chrono::{Duration, Utc};
use common::{World, add_user, mail};
use evalora_database::{DbError, NewRefreshToken, NewUser, OneTimePurpose, Rotation};
use evalora_domain::api::{AiProviderInput, SupportRequest, UpdateProfile};
use evalora_domain::{ProviderKind, Role, Theme};
use sqlx::PgPool;

fn token(hash: &[u8]) -> NewRefreshToken<'static> {
    NewRefreshToken {
        hash: hash.to_vec(),
        user_agent: "Browser",
        ip_address: "127.0.0.1",
        expires_at: Utc::now() + Duration::days(30),
    }
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn a_new_account_can_start_working(pool: PgPool) {
    let world = World::new(pool).await;
    let me = world.db.me(world.user).await.unwrap().unwrap();
    assert_eq!(me.organizations[0].role, Role::Owner);
    assert!(me.has_password && !me.email_verified);
    let profile = UpdateProfile { name: "Ana B".into(), headline: "CTO".into(), theme: Theme::Light };
    world.db.update_profile(world.user, &profile).await.unwrap();
    world.db.mark_verified(world.user).await.unwrap();
    let me = world.db.me(world.user).await.unwrap().unwrap();
    assert_eq!((me.name.as_str(), me.theme, me.email_verified), ("Ana B", Theme::Light, true));

    let user = NewUser { email: "ana@example.com", name: "Copy", password_hash: None, email_verified: false };
    assert!(matches!(world.db.create_user(user).await, Err(DbError::Conflict(_))));
    let ticket = SupportRequest { topic: "Help".into(), message: "Please".into() };
    world.db.create_support_ticket(world.user, &ticket).await.unwrap();
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn refresh_tokens_rotate_and_detect_replay(pool: PgPool) {
    let World { db, pool, user, .. } = World::new(pool).await;
    let family = db.start_refresh_family(user, token(b"one")).await.unwrap();
    assert_eq!(db.rotate_refresh(b"one", token(b"two")).await.unwrap(), Rotation::Rotated { user, family });
    // Two windows racing within the grace period both succeed.
    assert_eq!(db.rotate_refresh(b"one", token(b"two-b")).await.unwrap(), Rotation::Rotated { user, family });
    assert_eq!(db.devices(user).await.unwrap().len(), 1);
    assert!(db.is_family_active(user, family).await.unwrap());

    sqlx::query("UPDATE refresh_tokens SET used_at = now() - interval '1 minute' WHERE token_hash = 'one'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(db.rotate_refresh(b"one", token(b"x")).await.unwrap(), Rotation::Replayed { user });
    assert_eq!(db.rotate_refresh(b"two", token(b"y")).await.unwrap(), Rotation::Invalid);
    assert!(!db.is_family_active(user, family).await.unwrap());
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn changing_a_password_signs_out_other_devices(pool: PgPool) {
    let World { db, user, .. } = World::new(pool).await;
    let here = db.start_refresh_family(user, token(b"here")).await.unwrap();
    let there = db.start_refresh_family(user, token(b"there")).await.unwrap();
    db.set_password(user, "new", Some(here)).await.unwrap();
    assert!(db.is_family_active(user, here).await.unwrap());
    assert!(!db.is_family_active(user, there).await.unwrap());
    db.revoke_family_by_token(b"here").await.unwrap();
    assert!(db.devices(user).await.unwrap().is_empty());
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn one_time_tokens_work_once_and_for_one_purpose(pool: PgPool) {
    let World { db, user, .. } = World::new(pool).await;
    let hour = Duration::hours(1);
    db.create_one_time_token(user, OneTimePurpose::ResetPassword, b"t", hour, Some(&mail())).await.unwrap();
    assert_eq!(db.consume_one_time_token(OneTimePurpose::VerifyEmail, b"t").await.unwrap(), None);
    assert_eq!(db.consume_one_time_token(OneTimePurpose::ResetPassword, b"t").await.unwrap(), Some(user));
    assert_eq!(db.consume_one_time_token(OneTimePurpose::ResetPassword, b"t").await.unwrap(), None);
    db.create_one_time_token(user, OneTimePurpose::ResetPassword, b"old", -hour, Some(&mail()))
        .await
        .unwrap();
    assert_eq!(db.consume_one_time_token(OneTimePurpose::ResetPassword, b"old").await.unwrap(), None);
    db.create_one_time_token(user, OneTimePurpose::AppSignIn, b"app", hour, None).await.unwrap();
    assert_eq!(db.consume_one_time_token(OneTimePurpose::AppSignIn, b"app").await.unwrap(), Some(user));

    let queued = db.claim_mail(10).await.unwrap();
    assert_eq!(queued.len(), 2);
    assert!(db.claim_mail(10).await.unwrap().is_empty(), "claimed mail waits before a retry");
    db.mail_sent(queued[0].id).await.unwrap();
    db.mail_failed(queued[1].id, "timeout").await.unwrap();
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn an_organization_never_loses_its_last_owner(pool: PgPool) {
    let world = World::new(pool).await;
    let bo = world.member("bo@example.com", "member").await;
    let db = &world.db;
    assert!(matches!(db.set_member(world.org, world.user, None).await, Err(DbError::Conflict(_))));
    assert!(matches!(
        db.set_member(world.org, world.user, Some(Role::Member)).await,
        Err(DbError::Conflict(_))
    ));
    assert!(matches!(db.delete_user(world.user).await, Err(DbError::Conflict(_))));
    db.set_member(world.org, bo, Some(Role::Owner)).await.unwrap();
    db.set_member(world.org, world.user, None).await.unwrap();
    assert_eq!(db.organization_role(world.org, world.user).await.unwrap(), None);
    // Bo now owns both organizations alone, so both go with the account.
    db.delete_user(bo).await.unwrap();
    assert!(matches!(db.organization_name(world.org).await, Err(DbError::NotFound)));
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn team_invitations_admit_only_the_invited_address(pool: PgPool) {
    let World { db, user, org, .. } = World::new(pool).await;
    let soon = Utc::now() + Duration::days(7);
    let invite = |hash: &'static [u8]| {
        let db = db.clone();
        async move {
            db.create_team_invitation(org, "bo@example.com", Role::Reviewer, hash, user, soon, &mail()).await
        }
    };
    invite(b"t1").await.unwrap();
    assert!(matches!(invite(b"t2").await, Err(DbError::Conflict(_))));
    let eve = add_user(&db, "eve@example.com").await;
    let bo = add_user(&db, "bo@example.com").await;
    assert!(matches!(db.accept_team_invitation(b"t1", eve).await, Err(DbError::Conflict(_))));
    assert_eq!(db.accept_team_invitation(b"t1", bo).await.unwrap(), org);
    assert!(matches!(db.accept_team_invitation(b"t1", bo).await, Err(DbError::NotFound)));
    assert_eq!(db.organization_role(org, bo).await.unwrap(), Some(Role::Reviewer));
    assert!(matches!(invite(b"t3").await, Err(DbError::Conflict(_))), "already a member");
    assert!(db.team_invitations(org).await.unwrap().is_empty());
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn a_stored_provider_key_cannot_be_redirected(pool: PgPool) {
    let World { db, org, .. } = World::new(pool).await;
    let mut input = AiProviderInput {
        name: "Main".into(),
        kind: ProviderKind::OpenAiCompatible,
        base_url: "https://a.example".into(),
        api_key: None,
        chat_model: "m".into(),
        stt_model: String::new(),
        tts_model: String::new(),
        tts_voice: String::new(),
        priority: 0,
        is_enabled: true,
    };
    let id = db.save_provider(org, None, &input, Some(b"sealed".to_vec())).await.unwrap();
    input.name = "Renamed".into();
    db.save_provider(org, Some(id), &input, None).await.unwrap();
    assert!(db.ai_providers(org).await.unwrap()[0].has_api_key, "kept when nothing sensitive changed");
    input.base_url = "https://attacker.example".into();
    db.save_provider(org, Some(id), &input, None).await.unwrap();
    assert!(!db.ai_providers(org).await.unwrap()[0].has_api_key, "dropped when the destination changed");
    assert_eq!(db.active_providers(org).await.unwrap()[0].kind, ProviderKind::OpenAiCompatible);
    db.delete_provider(org, id).await.unwrap();
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn api_keys_stop_working_when_revoked_or_expired(pool: PgPool) {
    let World { db, user, org, .. } = World::new(pool).await;
    let key = db.create_api_key(org, user, "CI", "evk_abc", b"k1", None).await.unwrap();
    db.create_api_key(org, user, "Old", "evk_old", b"k2", Some(Utc::now() - Duration::days(1)))
        .await
        .unwrap();
    assert_eq!(db.api_key_owner(b"k1").await.unwrap().unwrap().organization_id, org);
    assert!(db.api_key_owner(b"k2").await.unwrap().is_none());
    assert_eq!(db.api_keys(org).await.unwrap().len(), 2);
    db.revoke_api_key(org, key.id).await.unwrap();
    assert!(db.api_key_owner(b"k1").await.unwrap().is_none());
}
