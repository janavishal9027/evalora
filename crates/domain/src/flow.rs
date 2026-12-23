//! The interview state machine.
//!
//! The language model writes the words, but this module decides which moves it
//! may make. That keeps an interview from stalling on a question, skipping one,
//! or running past its follow-up budget, whatever the model returns.

use crate::Phase;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowState {
    pub phase: Phase,
    pub question_index: usize,
    pub follow_ups_asked: usize,
}

/// What the interviewer does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// Introduce the interview and ask the first question.
    Greet,
    /// Answer the candidate's own question, or repeat the current one.
    Clarify,
    /// Probe the current question.
    FollowUp,
    /// Acknowledge, then ask the question at this index.
    Ask(usize),
    /// Every question is done: ask whether there is anything to add.
    Wrap,
    /// Thank the candidate and end.
    Finish,
}

/// The moves open to the interviewer for one turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Options {
    /// Only one move is legal.
    Only(Move),
    /// The model may stay on the question or advance.
    Either { stay: Move, advance: Move },
}

impl Default for FlowState {
    fn default() -> Self {
        Self { phase: Phase::Greeting, question_index: 0, follow_ups_asked: 0 }
    }
}

impl FlowState {
    /// Decides the legal moves after the candidate's latest message.
    /// `None` means the interview is over.
    pub fn options(&self, reply: Option<&str>, questions: usize, budget: usize) -> Option<Options> {
        match self.phase {
            Phase::Completed => None,
            Phase::Greeting if questions == 0 => Some(Options::Only(Move::Wrap)),
            Phase::Greeting => Some(Options::Only(Move::Greet)),
            Phase::Closing => Some(Options::Only(Move::Finish)),
            Phase::Asking => {
                let advance = self.advance(questions);
                let reply = reply.unwrap_or_default();
                if wants_to_move_on(reply) {
                    Some(Options::Only(advance))
                } else if asks_for_clarification(reply) {
                    // Helping the candidate understand never costs a follow-up.
                    Some(Options::Either { stay: Move::Clarify, advance })
                } else if self.follow_ups_asked < budget {
                    Some(Options::Either { stay: Move::FollowUp, advance })
                } else {
                    Some(Options::Only(advance))
                }
            }
        }
    }

    /// The move that leaves the current question.
    pub fn advance(&self, questions: usize) -> Move {
        let next = self.question_index + 1;
        if next < questions { Move::Ask(next) } else { Move::Wrap }
    }

    /// The state after making a move.
    #[must_use]
    pub fn after(self, made: Move) -> Self {
        match made {
            Move::Greet => Self { phase: Phase::Asking, question_index: 0, follow_ups_asked: 0 },
            Move::Clarify => self,
            Move::FollowUp => Self { follow_ups_asked: self.follow_ups_asked + 1, ..self },
            Move::Ask(index) => Self { phase: Phase::Asking, question_index: index, follow_ups_asked: 0 },
            Move::Wrap => Self { phase: Phase::Closing, ..self },
            Move::Finish => Self { phase: Phase::Completed, ..self },
        }
    }

    /// The move that returns to the previous question, if there is one.
    pub fn back(&self) -> Option<Move> {
        match self.phase {
            Phase::Asking => self.question_index.checked_sub(1).map(Move::Ask),
            Phase::Closing => Some(Move::Ask(self.question_index)),
            Phase::Greeting | Phase::Completed => None,
        }
    }
}

fn normalized(text: &str) -> String {
    let lower = text.to_lowercase().replace('\u{2019}', "'");
    lower.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A short, explicit request to leave the question. Longer messages are treated
/// as answers, so "we decided to move on from Kafka because..." is not a skip.
fn wants_to_move_on(reply: &str) -> bool {
    const PHRASES: &[&str] = &[
        "next question",
        "move on",
        "skip this",
        "skip it",
        "skip that",
        "skip the question",
        "let's skip",
        "pass on this",
        "continue to the next",
    ];
    let text = normalized(reply);
    let bare = text.trim_matches(|c: char| !c.is_alphanumeric());
    text.split(' ').count() <= 10
        && !text.contains("don't")
        && !text.contains("do not")
        && (matches!(bare, "skip" | "pass" | "next") || PHRASES.iter().any(|p| text.contains(p)))
}

fn asks_for_clarification(reply: &str) -> bool {
    const PHRASES: &[&str] = &[
        "can you repeat",
        "could you repeat",
        "repeat the question",
        "say that again",
        "can you clarify",
        "could you clarify",
        "what do you mean",
        "can you explain the question",
        "rephrase",
        "i don't understand the question",
        "i didn't catch",
    ];
    let text = normalized(reply);
    let words = text.split(' ').count();
    (words <= 30 && text.ends_with('?')) || (words <= 25 && PHRASES.iter().any(|p| text.contains(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asking(index: usize, asked: usize) -> FlowState {
        FlowState { phase: Phase::Asking, question_index: index, follow_ups_asked: asked }
    }

    #[test]
    fn starts_by_greeting_then_asks() {
        let state = FlowState::default();
        assert_eq!(state.options(None, 3, 2), Some(Options::Only(Move::Greet)));
        assert_eq!(state.after(Move::Greet), asking(0, 0));
    }

    #[test]
    fn follow_ups_stop_at_the_budget() {
        let answer = Some("I built a queue.");
        assert_eq!(
            asking(0, 1).options(answer, 3, 2),
            Some(Options::Either { stay: Move::FollowUp, advance: Move::Ask(1) })
        );
        assert_eq!(asking(0, 2).options(answer, 3, 2), Some(Options::Only(Move::Ask(1))));
    }

    #[test]
    fn the_last_question_leads_to_wrap_up_and_then_the_end() {
        let state = asking(2, 2);
        assert_eq!(state.options(Some("Done."), 3, 2), Some(Options::Only(Move::Wrap)));
        let closing = state.after(Move::Wrap);
        assert_eq!(closing.options(Some("No, thanks"), 3, 2), Some(Options::Only(Move::Finish)));
        assert_eq!(closing.after(Move::Finish).options(Some("hello?"), 3, 2), None);
    }

    #[test]
    fn explicit_skips_advance_even_with_budget_left() {
        for text in ["Skip", "next question please", "Can we move on?", "I'd like to pass on this one"] {
            assert_eq!(asking(0, 0).options(Some(text), 3, 2), Some(Options::Only(Move::Ask(1))), "{text}");
        }
    }

    #[test]
    fn answers_that_mention_moving_on_are_not_skips() {
        for text in [
            "We decided to move on from the monolith because deployments took four hours and blocked every team",
            "Please don't skip this one, let me think",
            "Sure, go ahead",
        ] {
            assert!(!wants_to_move_on(text), "{text}");
        }
    }

    #[test]
    fn clarification_is_free_even_when_the_budget_is_spent() {
        let options = asking(1, 2).options(Some("Could you repeat the question?"), 3, 2);
        assert_eq!(options, Some(Options::Either { stay: Move::Clarify, advance: Move::Ask(2) }));
        assert_eq!(asking(1, 2).after(Move::Clarify), asking(1, 2));
    }

    #[test]
    fn going_back_resets_the_follow_up_count() {
        assert_eq!(asking(0, 0).back(), None);
        let back = asking(2, 1).back().map(|m| asking(2, 1).after(m));
        assert_eq!(back, Some(asking(1, 0)));
    }

    #[test]
    fn every_interview_terminates() {
        for questions in 0..5 {
            for budget in 0..5 {
                let mut state = FlowState::default();
                let mut turns = 0;
                while let Some(options) = state.options(Some("An answer."), questions, budget) {
                    // The most talkative model possible: always stay when allowed.
                    let made = match options {
                        Options::Only(only) => only,
                        Options::Either { stay, .. } => stay,
                    };
                    state = state.after(made);
                    turns += 1;
                    assert!(turns <= 3 + questions * (budget + 1), "runaway interview");
                }
                assert_eq!(state.phase, Phase::Completed);
            }
        }
    }
}
