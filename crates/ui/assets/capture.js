// Audio worklet: turns microphone input into 16 kHz mono PCM in 100 ms frames.
class Capture extends AudioWorkletProcessor {
  constructor() {
    super();
    this.ratio = sampleRate / 16000;
    this.sum = 0;
    this.count = 0;
    this.position = 0;
    this.frame = new Int16Array(1600);
    this.length = 0;
  }

  process([input]) {
    const samples = input[0];
    if (!samples) return true;
    for (const sample of samples) {
      // Averaging the samples that fall into one output sample is a cheap low-pass filter.
      this.sum += sample;
      this.count += 1;
      this.position += 1;
      if (this.position < this.ratio) continue;
      this.position -= this.ratio;
      const value = Math.max(-1, Math.min(1, this.sum / this.count));
      this.sum = this.count = 0;
      this.frame[this.length++] = value * 32767;
      if (this.length === this.frame.length) {
        this.port.postMessage(this.frame.buffer, [this.frame.buffer]);
        this.frame = new Int16Array(1600);
        this.length = 0;
      }
    }
    return true;
  }
}
registerProcessor("capture", Capture);
