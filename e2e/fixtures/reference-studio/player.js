/**
 * E2E reference double - not HyperRattle. It checks the E2E suite, never the product.
 */
import { activeFault } from "./faults.js";
import { DEMOS, drawScene, parseScene } from "./scene.js";

const fault = activeFault();

class ReferencePlayer extends HTMLElement {
  #scene = parseScene(DEMOS[0].html);
  #canvas = document.createElement("canvas");
  #time = 0;
  #paused = true;
  #frame = 0;
  #shown = 0;

  constructor() {
    super();
    this.#canvas.width = DEMOS[0].width;
    this.#canvas.height = DEMOS[0].height;
    this.#canvas.style.cssText = "display: block; width: 960px; max-width: 100%";
    this.attachShadow({ mode: "open" }).append(this.#canvas);
    this.#show(0);
  }

  get currentTime() { return this.#time; }
  set currentTime(seconds) { this.seek(seconds); }
  get paused() { return this.#paused; }
  get duration() { return this.#scene.duration; }

  seek(seconds) {
    if (fault === "player-ignores-seek") return;
    this.#show(seconds);
    if (!this.#paused) this.#run();
  }

  play() {
    if (!this.#paused) return;
    this.#paused = false;
    if (this.#time >= this.duration) this.#show(0);
    this.#run();
  }

  pause() {
    this.#paused = true;
    if (fault !== "player-pause-ignored") cancelAnimationFrame(this.#frame);
  }

  #show(seconds) {
    this.#time = Math.min(this.duration, Math.max(0, seconds));
    drawScene(this.#canvas, this.#scene, this.#time);
    if (fault === "player-seek-drifts") {
      const ctx = this.#canvas.getContext("2d");
      ctx.fillStyle = "#ff00ff";
      ctx.fillRect(0, 0, 5 * ++this.#shown, 20);
    }
  }

  #run() {
    cancelAnimationFrame(this.#frame);
    const origin = performance.now() - this.#time * 1000;
    const tick = (now) => {
      // The first frame timestamp can be older than `origin`.
      this.#show(Math.max(this.#time, (now - origin) / 1000));
      if (this.#time < this.duration) this.#frame = requestAnimationFrame(tick);
      else this.#paused = true;
    };
    this.#frame = requestAnimationFrame(tick);
  }
}

customElements.define("hyperframes-player", ReferencePlayer);
window.__HYPERRATTLE_READY__ = true;
