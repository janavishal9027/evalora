use std::collections::VecDeque;

use crate::SAMPLE_RATE;

const FRAME: usize = SAMPLE_RATE as usize / 50; // 20 ms

#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    /// Speech must last this long to count, which filters clicks and coughs.
    pub start_ms: usize,
    /// Silence that ends an utterance. Long enough for a thinking pause.
    pub end_ms: usize,
    /// Audio kept from before speech was detected, so first syllables survive.
    pub preroll_ms: usize,
    /// Longer speech is delivered in pieces of this size.
    pub max_ms: usize,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self { start_ms: 120, end_ms: 1_100, preroll_ms: 300, max_ms: 60_000 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VadEvent {
    SpeechStarted,
    Utterance(Vec<i16>),
}

/// Energy-based voice activity detection with an adaptive noise floor.
pub struct Vad {
    start_frames: usize,
    end_frames: usize,
    preroll_frames: usize,
    max_frames: usize,
    pending: Vec<i16>,
    preroll: VecDeque<Vec<i16>>,
    speech: Vec<i16>,
    noise_floor: f32,
    loud_frames: usize,
    quiet_frames: usize,
    speaking: bool,
    /// While the interviewer's voice is playing, some of it leaks into the
    /// microphone, so interruptions must be clearly louder.
    playback: bool,
}

impl Vad {
    const MIN_THRESHOLD: f32 = 350.0;

    pub fn new(config: VadConfig) -> Self {
        Self {
            start_frames: (config.start_ms / 20).max(1),
            end_frames: (config.end_ms / 20).max(1),
            preroll_frames: config.preroll_ms / 20,
            max_frames: (config.max_ms / 20).max(1),
            pending: Vec::new(),
            preroll: VecDeque::new(),
            speech: Vec::new(),
            noise_floor: 100.0,
            loud_frames: 0,
            quiet_frames: 0,
            speaking: false,
            playback: false,
        }
    }

    pub fn set_playback(&mut self, playing: bool) {
        self.playback = playing;
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking
    }

    /// Feeds audio in chunks of any size.
    pub fn push(&mut self, samples: &[i16]) -> Vec<VadEvent> {
        self.pending.extend_from_slice(samples);
        let mut events = Vec::new();
        while self.pending.len() >= FRAME {
            let frame: Vec<i16> = self.pending.drain(..FRAME).collect();
            self.frame(frame, &mut events);
        }
        events
    }

    /// Ends the current utterance early, for example when the candidate mutes.
    pub fn flush(&mut self) -> Option<Vec<i16>> {
        self.pending.clear();
        self.preroll.clear();
        self.loud_frames = 0;
        self.quiet_frames = 0;
        std::mem::take(&mut self.speaking).then(|| std::mem::take(&mut self.speech))
    }

    fn frame(&mut self, frame: Vec<i16>, events: &mut Vec<VadEvent>) {
        let energy = rms(&frame);
        let boost = if self.playback { 2.5 } else { 1.0 };
        let loud = energy > (self.noise_floor * 3.0).max(Self::MIN_THRESHOLD) * boost;

        if self.speaking {
            self.speech.extend_from_slice(&frame);
            self.quiet_frames = if loud { 0 } else { self.quiet_frames + 1 };
            if self.quiet_frames >= self.end_frames {
                events.extend(self.flush().map(VadEvent::Utterance));
            } else if self.speech.len() >= self.max_frames * FRAME {
                events.push(VadEvent::Utterance(std::mem::take(&mut self.speech)));
            }
            return;
        }

        if loud {
            self.loud_frames += 1;
        } else {
            self.loud_frames = 0;
            // Follow the room slowly upwards and quickly downwards.
            let rate = if energy < self.noise_floor { 0.2 } else { 0.02 };
            self.noise_floor += (energy - self.noise_floor) * rate;
        }
        self.preroll.push_back(frame);
        while self.preroll.len() > self.preroll_frames + self.start_frames {
            self.preroll.pop_front();
        }
        if self.loud_frames >= self.start_frames {
            self.speaking = true;
            self.quiet_frames = 0;
            self.loud_frames = 0;
            self.speech = self.preroll.drain(..).flatten().collect();
            events.push(VadEvent::SpeechStarted);
        }
    }
}

fn rms(frame: &[i16]) -> f32 {
    let sum: f64 = frame.iter().map(|s| f64::from(*s).powi(2)).sum();
    (sum / frame.len().max(1) as f64).sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(ms: usize, amplitude: f32) -> Vec<i16> {
        (0..SAMPLE_RATE as usize * ms / 1000).map(|i| ((i as f32 * 0.2).sin() * amplitude) as i16).collect()
    }

    fn run(vad: &mut Vad, audio: &[i16]) -> Vec<VadEvent> {
        audio.chunks(777).flat_map(|chunk| vad.push(chunk)).collect()
    }

    #[test]
    fn finds_one_utterance_and_keeps_its_start() {
        let mut vad = Vad::new(VadConfig::default());
        let audio = [tone(1000, 20.0), tone(800, 6000.0), tone(1500, 20.0)].concat();
        let events = run(&mut vad, &audio);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], VadEvent::SpeechStarted);
        let VadEvent::Utterance(speech) = &events[1] else { panic!("expected speech") };
        let ms = speech.len() * 1000 / SAMPLE_RATE as usize;
        // 300 ms of lead-in + 800 ms of speech + 1100 ms of trailing silence.
        assert!((2100..=2300).contains(&ms), "{ms} ms");
    }

    #[test]
    fn a_thinking_pause_does_not_split_an_answer() {
        let mut vad = Vad::new(VadConfig::default());
        let audio = [tone(500, 6000.0), tone(700, 20.0), tone(500, 6000.0), tone(1500, 20.0)].concat();
        let utterances =
            run(&mut vad, &audio).into_iter().filter(|e| matches!(e, VadEvent::Utterance(_))).count();
        assert_eq!(utterances, 1);
    }

    #[test]
    fn clicks_and_steady_noise_are_ignored() {
        let mut vad = Vad::new(VadConfig::default());
        assert!(run(&mut vad, &[tone(500, 20.0), tone(60, 9000.0), tone(500, 20.0)].concat()).is_empty());
        assert!(run(&mut vad, &tone(5000, 300.0)).is_empty());
    }

    #[test]
    fn echo_during_playback_does_not_interrupt() {
        let mut vad = Vad::new(VadConfig::default());
        vad.set_playback(true);
        assert!(run(&mut vad, &tone(1000, 1000.0)).is_empty());
        assert_eq!(run(&mut vad, &tone(400, 8000.0)), [VadEvent::SpeechStarted]);
    }

    #[test]
    fn long_speech_arrives_in_pieces_without_losing_audio() {
        let mut vad = Vad::new(VadConfig { max_ms: 1000, preroll_ms: 0, ..Default::default() });
        let events = run(&mut vad, &tone(2600, 6000.0));
        let samples: usize = events
            .iter()
            .map(|e| if let VadEvent::Utterance(speech) = e { speech.len() } else { 0 })
            .sum::<usize>()
            + vad.flush().map_or(0, |rest| rest.len());
        assert_eq!(samples, SAMPLE_RATE as usize * 2600 / 1000);
    }
}
