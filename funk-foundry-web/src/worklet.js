// Plays the blocks the page sends, and says after each quantum how far it is. Runs on the browser's
// audio thread; the sound itself is made by the engine, in the page's wasm.
registerProcessor("funk-foundry", class extends AudioWorkletProcessor {
  constructor() {
    super();
    this.blocks = [];
    this.at = 0; // in the first block
    this.port.onmessage = (event) => this.blocks.push(event.data);
  }

  process(_inputs, [[left, right]]) {
    let done = 0;
    while (done < left.length && this.blocks.length > 0) {
      const block = this.blocks[0]; // left, right, left, right...
      const count = Math.min(left.length - done, block.length / 2 - this.at);
      for (let i = 0; i < count; i++) {
        left[done + i] = block[(this.at + i) * 2];
        right[done + i] = block[(this.at + i) * 2 + 1];
      }
      done += count;
      this.at += count;
      if (this.at * 2 === block.length) {
        this.blocks.shift();
        this.at = 0;
      }
    }
    this.port.postMessage([done, left.length]);
    return true;
  }
});
