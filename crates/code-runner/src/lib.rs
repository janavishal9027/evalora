//! Runs candidate code in an external sandbox. This crate only talks to the
//! sandbox over HTTP: untrusted code never executes on the Evalora server.

use std::time::Duration;

use async_trait::async_trait;
use evalora_domain::api::{CaseResult, ExecutionResult, TestCase};
use evalora_domain::scoring::outputs_match;
use serde::Deserialize;
use serde_json::json;

/// Languages offered in the editor, with the names the sandbox uses.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("python", "main.py"),
    ("javascript", "main.js"),
    ("typescript", "main.ts"),
    ("java", "Main.java"),
    ("c++", "main.cpp"),
    ("c", "main.c"),
    ("csharp", "main.cs"),
    ("go", "main.go"),
    ("rust", "main.rs"),
    ("ruby", "main.rb"),
    ("kotlin", "main.kt"),
    ("bash", "main.sh"),
];

const OUTPUT_LIMIT: usize = 20_000;

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("Code execution doesn't support {0:?}.")]
    UnsupportedLanguage(String),
    #[error("The code sandbox could not be reached.")]
    Unreachable,
    #[error("The code sandbox returned an error.")]
    Sandbox,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}

#[async_trait]
pub trait CodeRunner: Send + Sync {
    async fn run(&self, language: &str, code: &str, stdin: &str) -> Result<Output, RunError>;

    /// Runs every test case, stopping early if the program cannot even start.
    async fn run_cases(
        &self,
        language: &str,
        code: &str,
        cases: &[TestCase],
    ) -> Result<ExecutionResult, RunError> {
        let mut result = ExecutionResult::default();
        for (index, case) in cases.iter().enumerate() {
            let output = self.run(language, code, &case.input).await?;
            let passed = output.exit_code == Some(0) && outputs_match(&case.expected_output, &output.stdout);
            if index == 0 {
                result.stdout.clone_from(&output.stdout);
                result.exit_code = output.exit_code;
            }
            if result.stderr.is_empty() && !case.is_hidden {
                result.stderr.clone_from(&output.stderr);
            }
            result.cases.push(CaseResult {
                name: if case.is_hidden {
                    format!("Hidden case {}", index + 1)
                } else {
                    format!("Case {}", index + 1)
                },
                passed,
                actual_output: if case.is_hidden { String::new() } else { output.stdout },
            });
        }
        Ok(result)
    }
}

/// [Piston](https://github.com/engineer-man/piston) runs each program in its own
/// namespace with no network, a read-only system and hard resource limits.
pub struct PistonRunner {
    http: reqwest::Client,
    base_url: String,
}

impl PistonRunner {
    pub fn new(http: reqwest::Client, base_url: &str) -> Self {
        Self { http, base_url: base_url.trim_end_matches('/').into() }
    }
}

fn truncate(text: String) -> String {
    match text.char_indices().nth(OUTPUT_LIMIT) {
        Some((end, _)) => format!("{}\n[output truncated]", &text[..end]),
        None => text,
    }
}

#[async_trait]
impl CodeRunner for PistonRunner {
    async fn run(&self, language: &str, code: &str, stdin: &str) -> Result<Output, RunError> {
        #[derive(Deserialize)]
        struct Stage {
            #[serde(default)]
            stdout: String,
            #[serde(default)]
            stderr: String,
            code: Option<i32>,
            signal: Option<String>,
        }
        #[derive(Deserialize)]
        struct Reply {
            compile: Option<Stage>,
            run: Stage,
        }

        let (_, file) = LANGUAGES
            .iter()
            .find(|(name, _)| *name == language)
            .ok_or_else(|| RunError::UnsupportedLanguage(language.into()))?;
        let body = json!({
            "language": language,
            "version": "*",
            "files": [{ "name": file, "content": code }],
            "stdin": stdin,
            "compile_timeout": 10_000,
            "run_timeout": 3_000,
            "run_memory_limit": 256 * 1024 * 1024,
        });
        let response = self
            .http
            .post(format!("{}/api/v2/execute", self.base_url))
            .json(&body)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|error| {
                tracing::error!(%error, "code sandbox unreachable");
                RunError::Unreachable
            })?;
        if !response.status().is_success() {
            let status = response.status();
            let detail = response.text().await.unwrap_or_default();
            tracing::error!(%status, detail, "code sandbox rejected a run");
            return Err(RunError::Sandbox);
        }
        let reply: Reply = response.json().await.map_err(|_| RunError::Sandbox)?;
        if let Some(compile) = reply.compile.filter(|stage| stage.code != Some(0)) {
            let stderr = if compile.stderr.is_empty() { compile.stdout } else { compile.stderr };
            return Ok(Output {
                stderr: truncate(stderr),
                exit_code: compile.code.or(Some(1)),
                ..Default::default()
            });
        }
        let mut stderr = reply.run.stderr;
        if reply.run.signal.as_deref() == Some("SIGKILL") {
            stderr.push_str("\nStopped: the program used too much time or memory.");
        }
        Ok(Output { stdout: truncate(reply.run.stdout), stderr: truncate(stderr), exit_code: reply.run.code })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Doubles its input.
    struct Doubler;

    #[async_trait]
    impl CodeRunner for Doubler {
        async fn run(&self, _: &str, _: &str, stdin: &str) -> Result<Output, RunError> {
            let doubled = stdin.trim().parse::<i64>().unwrap_or_default() * 2;
            Ok(Output { stdout: format!("{doubled}\n"), stderr: String::new(), exit_code: Some(0) })
        }
    }

    #[tokio::test]
    async fn grades_cases_without_leaking_hidden_output() {
        let case = |input: &str, expected: &str, is_hidden| TestCase {
            input: input.into(),
            expected_output: expected.into(),
            is_hidden,
        };
        let cases = [case("2", "4", false), case("5", "11", false), case("7", "14", true)];
        let result = Doubler.run_cases("python", "", &cases).await.unwrap();
        assert_eq!(result.cases.iter().map(|c| c.passed).collect::<Vec<_>>(), [true, false, true]);
        assert_eq!(result.cases[1].actual_output, "10\n");
        assert_eq!(result.cases[2].actual_output, "");
        assert_eq!(result.passed(), 2);
    }

    #[test]
    fn long_output_is_cut_on_a_character_boundary() {
        assert!(truncate("é".repeat(OUTPUT_LIMIT + 5)).ends_with("[output truncated]"));
    }
}
