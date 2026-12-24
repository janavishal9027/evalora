//! Every message Evalora sends. Values are escaped for HTML here, so callers
//! pass plain text.

use crate::Email;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Subjects are headers: a newline in one would inject others.
fn subject(text: String) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn build(subject_line: String, paragraphs: &[String], action: Option<(&str, &str)>) -> Email {
    let mut text = paragraphs.join("\n\n");
    let mut html: String =
        paragraphs.iter().map(|p| format!("<p style=\"margin:0 0 16px\">{}</p>", escape(p))).collect();
    if let Some((label, link)) = action {
        text.push_str(&format!("\n\n{label}: {link}"));
        let link = escape(link);
        html.push_str(&format!(
            "<p style=\"margin:24px 0\"><a href=\"{link}\" style=\"background:#c05a3c;color:#ffffff;padding:12px 20px;border-radius:8px;text-decoration:none;font-weight:600\">{}</a></p><p style=\"margin:0;font-size:13px;color:#6b645a\">Nothing happens? Open Evalora, choose Open a link, and paste this:<br>{link}</p>",
            escape(label)
        ));
    }
    let html = format!(
        "<div style=\"background:#f5f2eb;padding:32px 16px;font-family:system-ui,sans-serif;font-size:16px;line-height:1.5;color:#2b2722\"><div style=\"max-width:520px;margin:0 auto;background:#ffffff;border-radius:12px;padding:32px\"><p style=\"margin:0 0 24px;font-weight:700;letter-spacing:1px\">Evalora</p>{html}</div></div>"
    );
    Email { subject: subject(subject_line), text, html }
}

pub fn verify_email(name: &str, link: &str) -> Email {
    build(
        "Confirm your email address".into(),
        &[
            format!("Hi {name},"),
            "Confirm this address to finish setting up your Evalora account. The link works for 24 hours."
                .into(),
        ],
        Some(("Confirm email", link)),
    )
}

pub fn reset_password(name: &str, link: &str) -> Email {
    build(
        "Reset your Evalora password".into(),
        &[
            format!("Hi {name},"),
            "Use this link to choose a new password. It works once, for one hour.".into(),
            "If you didn't ask for this, you can ignore this email. Your password has not changed.".into(),
        ],
        Some(("Choose a new password", link)),
    )
}

pub fn team_invitation(inviter: &str, organization: &str, role: &str, link: &str) -> Email {
    build(
        format!("Join {organization} on Evalora"),
        &[
            format!("{inviter} invited you to join {organization} on Evalora with the role {role}."),
            "The invitation expires in 7 days.".into(),
        ],
        Some(("Accept invitation", link)),
    )
}

pub fn interview_invitation(
    candidate: &str,
    organization: &str,
    interview: &str,
    expires: &str,
    link: &str,
) -> Email {
    build(
        format!("Your interview with {organization}: {interview}"),
        &[
            format!("Hi {candidate},"),
            format!("{organization} invited you to an interview: {interview}."),
            "An AI interviewer leads the conversation, and a person reviews the result. You can start whenever suits you, and pick up where you left off if you're disconnected.".into(),
            format!("The link is for you only and expires on {expires}."),
        ],
        Some(("Start interview", link)),
    )
}

pub fn interview_reminder(
    candidate: &str,
    organization: &str,
    interview: &str,
    expires: &str,
    link: &str,
) -> Email {
    build(
        format!("Reminder: your interview link expires on {expires}"),
        &[
            format!("Hi {candidate},"),
            format!(
                "Your interview with {organization}, {interview}, is still waiting. The link expires on {expires}."
            ),
        ],
        Some(("Continue interview", link)),
    )
}

pub fn support_request(name: &str, email: &str, topic: &str, message: &str) -> Email {
    build(format!("Support: {topic}"), &[format!("From {name} ({email}):"), message.to_owned()], None)
}

pub fn interview_completed(candidate: &str, interview: &str, link: &str) -> Email {
    build(
        format!("{candidate} finished {interview}"),
        &[format!("{candidate} finished the interview {interview}. The transcript is ready to read.")],
        Some(("Open session", link)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_is_escaped_and_text_keeps_the_link() {
        let email = team_invitation("<b>Eve</b>", "A&B", "Member", "https://x.test/join?t=1&u=2");
        assert!(email.html.contains("&lt;b&gt;Eve&lt;/b&gt;") && !email.html.contains("<b>Eve"));
        assert!(email.html.contains("t=1&amp;u=2"));
        assert!(email.text.ends_with("https://x.test/join?t=1&u=2"));
    }

    #[test]
    fn subjects_cannot_contain_line_breaks() {
        let email = interview_completed("Eve\r\nBcc: a@b.co", "Rust", "https://x.test");
        assert_eq!(email.subject, "Eve Bcc: a@b.co finished Rust");
    }
}
