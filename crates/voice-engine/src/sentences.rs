/// Collects streamed text and releases it in speakable sentences.
#[derive(Debug, Default)]
pub struct SentenceSplitter {
    buffer: String,
}

impl SentenceSplitter {
    /// Shorter pieces are joined to the next sentence, because very short clips sound choppy.
    const MIN_CHARS: usize = 12;

    pub fn push(&mut self, text: &str) -> Vec<String> {
        self.buffer.push_str(text);
        let mut sentences = Vec::new();
        while let Some(end) = self.boundary() {
            let sentence: String = self.buffer.drain(..end).collect();
            sentences.push(sentence.trim().to_owned());
        }
        sentences
    }

    /// Whatever is left when the text ends.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.buffer);
        let rest = rest.trim();
        (!rest.is_empty()).then(|| rest.to_owned())
    }

    fn boundary(&self) -> Option<usize> {
        let mut chars = self.buffer.char_indices().peekable();
        while let Some((index, c)) = chars.next() {
            let next = chars.peek().map(|(_, next)| *next);
            let ends = match c {
                // CJK punctuation needs no following space.
                '。' | '！' | '？' | '\n' => true,
                // A space must follow, so "3.5" and "node.js" stay whole.
                '.' | '!' | '?' | ':' => {
                    next.is_some_and(char::is_whitespace) && !self.is_abbreviation(index)
                }
                _ => false,
            };
            let end = index + c.len_utf8();
            if ends && self.buffer[..end].trim().chars().count() >= Self::MIN_CHARS {
                return Some(end);
            }
        }
        None
    }

    fn is_abbreviation(&self, dot: usize) -> bool {
        const KNOWN: &[&str] = &["e.g", "i.e", "etc", "vs", "mr", "mrs", "ms", "dr", "approx"];
        let word = self.buffer[..dot].rsplit(char::is_whitespace).next().unwrap_or_default();
        let word = word.trim_start_matches(['(', '"']).to_lowercase();
        KNOWN.contains(&word.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Vec<String> {
        let mut splitter = SentenceSplitter::default();
        let mut out = Vec::new();
        for c in text.chars() {
            out.extend(splitter.push(&c.to_string()));
        }
        out.extend(splitter.finish());
        out
    }

    #[test]
    fn splits_as_text_streams_in() {
        assert_eq!(
            split("Thanks for sharing that. What was the hardest part?"),
            ["Thanks for sharing that.", "What was the hardest part?"]
        );
    }

    #[test]
    fn keeps_numbers_names_and_abbreviations_whole() {
        assert_eq!(
            split("You cut latency by 3.5 times with node.js, e.g. by caching."),
            ["You cut latency by 3.5 times with node.js, e.g. by caching."]
        );
    }

    #[test]
    fn joins_very_short_openers() {
        assert_eq!(split("Great! Tell me more about it."), ["Great! Tell me more about it."]);
    }

    #[test]
    fn handles_chinese_punctuation() {
        assert_eq!(split("谢谢你的回答，我们继续下一个问题。你能介绍一下你的项目吗？").len(), 2);
    }
}
