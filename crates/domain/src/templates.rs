//! Starting points for new interviews, adapted from Aural's template library.

use uuid::Uuid;

use crate::api::{ChoiceOption, Criterion, InterviewInput, InterviewSettings, QuestionInput, TestCase};
use crate::{Difficulty, FollowUpDepth, InterviewKind, QuestionKind, Tone};

pub struct Template {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub kind: InterviewKind,
    objective: &'static str,
    tone: Tone,
    depth: FollowUpDepth,
    minutes: i32,
    criteria: &'static [(&'static str, &'static str)],
    questions: fn() -> Vec<QuestionInput>,
}

impl Template {
    pub fn find(id: &str) -> Option<&'static Template> {
        TEMPLATES.iter().find(|template| template.id == id)
    }

    /// An editable interview based on this template.
    pub fn to_interview(&self, project_id: Uuid) -> InterviewInput {
        InterviewInput {
            title: self.title.into(),
            description: self.description.into(),
            objective: self.objective.into(),
            kind: self.kind,
            settings: InterviewSettings {
                ai_tone: self.tone,
                follow_up_depth: self.depth,
                target_minutes: Some(self.minutes),
                ..Default::default()
            },
            criteria: self
                .criteria
                .iter()
                .map(|(name, description)| Criterion {
                    name: (*name).into(),
                    description: (*description).into(),
                    weight: 1,
                })
                .collect(),
            questions: (self.questions)(),
            ..InterviewInput::blank(project_id)
        }
    }
}

fn question(kind: QuestionKind, difficulty: Difficulty, text: &str) -> QuestionInput {
    QuestionInput { kind, difficulty, text: text.into(), ..Default::default() }
}

fn choice(kind: QuestionKind, text: &str, options: &[(&str, bool)]) -> QuestionInput {
    let options = options
        .iter()
        .map(|(label, is_correct)| ChoiceOption { label: (*label).into(), is_correct: *is_correct });
    QuestionInput { options: options.collect(), ..question(kind, Difficulty::Medium, text) }
}

pub const TEMPLATES: &[Template] = &[
    Template {
        id: "technical-screen",
        title: "Technical Screen",
        description: "Software engineering fundamentals through coding, system design and problem solving.",
        kind: InterviewKind::Technical,
        objective: "Assess technical depth, coding ability and approach to system design.",
        tone: Tone::Professional,
        depth: FollowUpDepth::Deep,
        minutes: 45,
        criteria: &[
            ("Problem solving", "Breaks problems down, finds edge cases and reaches efficient solutions."),
            ("Code quality", "Writes clear code with suitable data structures and algorithms."),
            ("System design", "Understands scalable architecture, trade-offs and component interactions."),
            ("Technical communication", "Explains decisions and reasoning clearly."),
        ],
        questions: || {
            vec![
                question(
                    QuestionKind::OpenEnded,
                    Difficulty::Easy,
                    "Walk me through a recent project where you solved a challenging technical problem. What was the problem, your approach and the outcome?",
                ),
                QuestionInput {
                    description: "Read integers separated by spaces from standard input and print the length of the longest run of consecutive values. An O(n) solution is expected.".into(),
                    expected_answer: "Put the numbers in a hash set, and count upwards only from values whose predecessor is missing. O(n) time and space.".into(),
                    starter_language: "python".into(),
                    starter_code: "numbers = list(map(int, input().split()))\n\n# Print the length of the longest consecutive sequence.\n".into(),
                    test_cases: vec![
                        TestCase { input: "100 4 200 1 3 2".into(), expected_output: "4".into(), is_hidden: false },
                        TestCase { input: "0 3 7 2 5 8 4 6 0 1".into(), expected_output: "9".into(), is_hidden: false },
                        TestCase { input: "5 5 5".into(), expected_output: "1".into(), is_hidden: true },
                        TestCase { input: "-2 -1 0 10".into(), expected_output: "3".into(), is_hidden: true },
                    ],
                    ..question(
                        QuestionKind::Coding,
                        Difficulty::Medium,
                        "Given a list of integers, find the length of the longest consecutive sequence. For example, 100 4 200 1 3 2 gives 4, for the sequence 1, 2, 3, 4.",
                    )
                },
                QuestionInput {
                    expected_answer: "Key generation and collisions, storage choice, caching for read-heavy traffic, redirects, analytics and rate limiting.".into(),
                    ..question(
                        QuestionKind::SystemDesign,
                        Difficulty::Medium,
                        "Design a URL shortening service. Sketch the main components, the storage strategy and how you would handle high traffic.",
                    )
                },
                choice(
                    QuestionKind::SingleChoice,
                    "What is the time complexity of inserting an element into a balanced binary search tree?",
                    &[("O(1)", false), ("O(log n)", true), ("O(n)", false), ("O(n log n)", false)],
                ),
                question(
                    QuestionKind::OpenEnded,
                    Difficulty::Medium,
                    "Describe your experience with CI/CD pipelines. How do you keep code quality high and deployments reliable?",
                ),
            ]
        },
    },
    Template {
        id: "behavioral",
        title: "Behavioral Interview",
        description: "Leadership, teamwork and communication through structured behavioral questions.",
        kind: InterviewKind::Behavioral,
        objective: "Understand past behavior in professional situations: collaboration, leadership and conflict.",
        tone: Tone::Friendly,
        depth: FollowUpDepth::Moderate,
        minutes: 30,
        criteria: &[
            ("Leadership", "Shows initiative and guides others toward shared goals."),
            ("Teamwork", "Works well with others and shares credit."),
            ("Adaptability", "Responds constructively to change, feedback and ambiguity."),
            ("Communication", "Explains ideas clearly and adapts to the audience."),
        ],
        questions: || {
            [
                "Tell me about a time you had to influence a decision without direct authority. How did you approach it?",
                "Describe a situation where you received critical feedback. How did you respond, and what did you change?",
                "Give an example of managing competing priorities with a tight deadline. What trade-offs did you make?",
                "Tell me about a project that didn't go as planned. What happened, and what would you do differently?",
            ]
            .map(|text| question(QuestionKind::Behavioral, Difficulty::Medium, text))
            .into()
        },
    },
    Template {
        id: "hr-screen",
        title: "Screening Call",
        description: "A short first conversation about background, motivation and logistics.",
        kind: InterviewKind::Hr,
        objective: "Decide whether the candidate meets the role's basic requirements and should move forward.",
        tone: Tone::Friendly,
        depth: FollowUpDepth::Moderate,
        minutes: 20,
        criteria: &[
            ("Role fit", "Background matches the role's core requirements."),
            ("Motivation", "Has a clear, genuine reason for applying."),
            ("Communication", "Expresses ideas concisely in conversation."),
        ],
        questions: || {
            vec![
                question(
                    QuestionKind::OpenEnded,
                    Difficulty::Easy,
                    "Tell me briefly about your background and what drew you to this role.",
                ),
                choice(
                    QuestionKind::SingleChoice,
                    "What is your current employment status?",
                    &[
                        ("Employed, actively looking", false),
                        ("Employed, open to opportunities", false),
                        ("Between roles", false),
                        ("Freelancing or contracting", false),
                    ],
                ),
                question(
                    QuestionKind::OpenEnded,
                    Difficulty::Easy,
                    "When could you start if you were offered the position?",
                ),
                question(
                    QuestionKind::OpenEnded,
                    Difficulty::Easy,
                    "What would you like to know about the role or the company?",
                ),
            ]
        },
    },
    Template {
        id: "managerial",
        title: "Engineering Manager Interview",
        description: "People leadership, delivery and stakeholder judgment for management roles.",
        kind: InterviewKind::Managerial,
        objective: "Assess how the candidate leads people, delivers through others and handles difficult trade-offs.",
        tone: Tone::Professional,
        depth: FollowUpDepth::Deep,
        minutes: 45,
        criteria: &[
            ("People leadership", "Coaches, gives honest feedback and builds trust."),
            ("Delivery", "Plans, prioritizes and ships through a team."),
            ("Judgment", "Weighs trade-offs and explains decisions with evidence."),
        ],
        questions: || {
            vec![
                question(
                    QuestionKind::Behavioral,
                    Difficulty::Medium,
                    "Tell me about someone on your team whose performance you turned around. What did you do, and how did you know it worked?",
                ),
                question(
                    QuestionKind::Scenario,
                    Difficulty::Hard,
                    "Two weeks before a committed launch, your most experienced engineer resigns. Talk me through your first three days.",
                ),
                question(
                    QuestionKind::Behavioral,
                    Difficulty::Medium,
                    "Describe a time you disagreed with your leadership about priorities. How did you handle it?",
                ),
                question(
                    QuestionKind::OpenEnded,
                    Difficulty::Medium,
                    "How do you decide what your team should not work on?",
                ),
            ]
        },
    },
    Template {
        id: "user-research",
        title: "User Research",
        description: "Open discovery of behavior, pain points and unmet needs.",
        kind: InterviewKind::Research,
        objective: "Learn how people use the product, what frustrates them and where the opportunities are.",
        tone: Tone::Casual,
        depth: FollowUpDepth::Deep,
        minutes: 30,
        criteria: &[
            ("Depth of insight", "Gives specific examples instead of generalizations."),
            ("Clarity of pain points", "Describes frustrations with concrete context."),
        ],
        questions: || {
            [
                "Walk me through a typical day when you use our product or a similar tool. What are you trying to get done?",
                "What is the most frustrating part of your current workflow? Can you describe a specific instance?",
                "How do you work around the limits you've run into?",
                "If you could change one thing about the product, what would it be and why?",
            ]
            .map(|text| question(QuestionKind::OpenEnded, Difficulty::Easy, text))
            .into()
        },
    },
    Template {
        id: "case-study",
        title: "Case Study",
        description: "Structured problem solving through a realistic business scenario.",
        kind: InterviewKind::Custom,
        objective: "Evaluate how the candidate structures an ambiguous problem and argues for a recommendation.",
        tone: Tone::Professional,
        depth: FollowUpDepth::Deep,
        minutes: 40,
        criteria: &[
            ("Analytical thinking", "Breaks ambiguity into parts and finds the key drivers."),
            ("Prioritization", "Separates high-impact areas from noise."),
            ("Recommendation", "Proposes actionable solutions backed by data or logic."),
        ],
        questions: || {
            vec![
                question(
                    QuestionKind::Scenario,
                    Difficulty::Medium,
                    "An online shop's conversion rate fell 15% last quarter. How would you find the root cause?",
                ),
                question(
                    QuestionKind::Whiteboard,
                    Difficulty::Medium,
                    "Sketch a decision tree showing which areas you would investigate first.",
                ),
                question(
                    QuestionKind::Scenario,
                    Difficulty::Hard,
                    "Your analysis shows mobile checkout abandonment rose 25%. Propose a plan to fix it, including how you would measure success.",
                ),
            ]
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_is_a_valid_interview() {
        for template in TEMPLATES {
            let interview = template.to_interview(Uuid::nil());
            assert_eq!(interview.validate(), Ok(()), "{}", template.id);
            assert!(!interview.questions.is_empty());
        }
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = TEMPLATES.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TEMPLATES.len());
    }
}
