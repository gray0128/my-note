import { getLocale, t } from "../i18n";
import { createIcon } from "../icons";
import { pickLocalized, type PluginStoryboardSpec } from "./catalog";

const SVG_NS = "http://www.w3.org/2000/svg";
const STAGE_INTERVAL_MS = 2600;
const EASE_OUT_EXPO = "cubic-bezier(0.22, 1, 0.36, 1)";

export interface MountedStoryboard {
  readonly element: HTMLElement;
  destroy(): void;
}

function prefersReducedMotion(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return false;
  }
  try {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

/**
 * Run a compositor-safe Web Animations API keyframe transition (`motion` / WAAPI pattern)
 * WITHOUT writing any inline `style="..."` attribute to the DOM (`SEC-06` strict CSP safe).
 */
function animateElement(
  el: Element,
  keyframes: Keyframe[],
  options: KeyframeAnimationOptions,
  reducedMotion: boolean,
): void {
  if (reducedMotion) return;
  const candidate = el as Element & {
    animate?: (kf: Keyframe[], opts: KeyframeAnimationOptions) => Animation;
  };
  if (typeof candidate.animate !== "function") return;
  try {
    candidate.animate(keyframes, options);
  } catch {
    // Ignore in synthetic test environments lacking full WAAPI support
  }
}

export function mountPluginStoryboard(
  pluginId: string,
  spec: PluginStoryboardSpec,
): MountedStoryboard {
  const locale = getLocale();
  const reduced = prefersReducedMotion();
  let stageIdx: 0 | 1 | 2 = 0;
  let playing = !reduced;
  let timer: number | null = null;

  const root = document.createElement("div");
  root.className = "plugin-storyboard";
  root.dataset.testid = `plugin-storyboard-${pluginId}`;
  root.dataset.stage = "0";
  root.dataset.playing = String(playing);

  // 1. Top Control & Step Scrubber Bar
  const topBar = document.createElement("div");
  topBar.className = "storyboard-topbar";

  const stepTabs = document.createElement("div");
  stepTabs.className = "storyboard-steps";
  stepTabs.setAttribute("role", "tablist");

  const stepBtns: HTMLButtonElement[] = [];
  spec.stages.forEach((st, i) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `storyboard-step-btn${i === 0 ? " is-active" : ""}`;
    btn.dataset.testid = `storyboard-step-${pluginId}-${i}`;
    btn.setAttribute("role", "tab");
    btn.setAttribute("aria-selected", String(i === 0));
    btn.textContent = pickLocalized(st.label, locale);
    btn.addEventListener("click", () => {
      playing = false;
      stopLoop();
      syncPlayBtn();
      setStage(i as 0 | 1 | 2, true);
    });
    stepBtns.push(btn);
    stepTabs.appendChild(btn);
  });

  const playBtn = document.createElement("button");
  playBtn.type = "button";
  playBtn.className = "btn btn-xs btn-ghost btn-icon-only storyboard-play-btn";
  playBtn.dataset.testid = `storyboard-toggle-${pluginId}`;

  const syncPlayBtn = (): void => {
    root.dataset.playing = String(playing);
    const label = playing ? t("plugins.animPause") : t("plugins.animPlay");
    playBtn.setAttribute("aria-label", label);
    playBtn.title = label;
    const sr = document.createElement("span");
    sr.className = "sr-only";
    sr.textContent = label;
    playBtn.replaceChildren(createIcon(playing ? "pause" : "play", "xs"), sr);
  };
  playBtn.addEventListener("click", () => {
    playing = !playing;
    syncPlayBtn();
    if (playing) {
      setStage(((stageIdx + 1) % 3) as 0 | 1 | 2, true);
      startLoop();
    } else {
      stopLoop();
    }
  });
  syncPlayBtn();

  topBar.append(stepTabs, playBtn);

  // 2. Vector Architecture Signal Flow (`Vivus`-style pathLength=100 stroke choreography)
  const flowWrap = document.createElement("div");
  flowWrap.className = "storyboard-flow-wrap";
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", "0 0 540 46");
  svg.setAttribute("class", "storyboard-flow-svg");
  svg.setAttribute("aria-hidden", "true");

  const nodePositions: ReadonlyArray<{ x: number; cx: number }> = [
    { x: 4, cx: 80 },
    { x: 194, cx: 270 },
    { x: 384, cx: 460 },
  ];
  const wirePositions: ReadonlyArray<{ x1: number; x2: number }> = [
    { x1: 158, x2: 192 },
    { x1: 348, x2: 382 },
  ];

  const wireGroups: SVGGElement[] = [];
  for (const w of wirePositions) {
    const g = document.createElementNS(SVG_NS, "g");
    g.setAttribute("class", "storyboard-wire");

    const baseLine = document.createElementNS(SVG_NS, "path");
    baseLine.setAttribute("d", `M ${w.x1} 23 L ${w.x2} 23`);
    baseLine.setAttribute("class", "storyboard-wire-base");

    const sigLine = document.createElementNS(SVG_NS, "path");
    sigLine.setAttribute("d", `M ${w.x1} 23 L ${w.x2} 23`);
    sigLine.setAttribute("pathLength", "100");
    sigLine.setAttribute("class", "storyboard-wire-signal");

    const arrow = document.createElementNS(SVG_NS, "polyline");
    arrow.setAttribute("points", `${w.x2 - 5},19 ${w.x2},23 ${w.x2 - 5},27`);
    arrow.setAttribute("class", "storyboard-wire-arrow");

    g.append(baseLine, sigLine, arrow);
    wireGroups.push(g);
    svg.appendChild(g);
  }

  const nodeGroups: SVGGElement[] = [];
  spec.nodes.forEach((nodeLabel, idx) => {
    const pos = nodePositions[idx]!;
    const g = document.createElementNS(SVG_NS, "g");
    g.setAttribute("class", "storyboard-node");

    const rect = document.createElementNS(SVG_NS, "rect");
    rect.setAttribute("x", String(pos.x));
    rect.setAttribute("y", "6");
    rect.setAttribute("width", "152");
    rect.setAttribute("height", "34");
    rect.setAttribute("rx", "7");
    rect.setAttribute("class", "storyboard-node-box");

    const txt = document.createElementNS(SVG_NS, "text");
    txt.setAttribute("x", String(pos.cx));
    txt.setAttribute("y", "27");
    txt.setAttribute("text-anchor", "middle");
    txt.setAttribute("class", "storyboard-node-text");
    txt.textContent = pickLocalized(nodeLabel, locale);

    g.append(rect, txt);
    nodeGroups.push(g);
    svg.appendChild(g);
  });

  flowWrap.appendChild(svg);

  // 3. Synchronized Scratchpad Preview Frame
  const screen = document.createElement("div");
  screen.className = "storyboard-screen";

  const screenHdr = document.createElement("div");
  screenHdr.className = "storyboard-screen-hdr";
  const dots = document.createElement("span");
  dots.className = "storyboard-screen-dots";
  dots.setAttribute("aria-hidden", "true");
  for (let d = 0; d < 3; d++) {
    const dot = document.createElement("span");
    dot.className = "storyboard-screen-dot";
    dots.appendChild(dot);
  }
  const hdrTitle = document.createElement("code");
  hdrTitle.className = "storyboard-screen-title";
  screenHdr.append(dots, hdrTitle);

  const linesHost = document.createElement("div");
  linesHost.className = "storyboard-lines";

  screen.append(screenHdr, linesHost);

  const captionEl = document.createElement("p");
  captionEl.className = "storyboard-caption";

  root.append(topBar, flowWrap, screen, captionEl);

  const setStage = (next: 0 | 1 | 2, withMotion: boolean): void => {
    stageIdx = next;
    root.dataset.stage = String(next);
    const stage = spec.stages[next]!;

    stepBtns.forEach((btn, i) => {
      const active = i === next;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-selected", String(active));
    });

    nodeGroups.forEach((g, i) => {
      const isCurrent = i === stage.activeNode;
      const isReached = i <= stage.activeNode;
      g.setAttribute("class", `storyboard-node${isCurrent ? " is-current" : ""}${isReached ? " is-reached" : ""}`);
      if (withMotion && isCurrent) {
        animateElement(
          g,
          [
            { opacity: 0.78 },
            { opacity: 1 },
          ],
          { duration: 240, easing: EASE_OUT_EXPO },
          reduced,
        );
      }
    });

    wireGroups.forEach((wg, i) => {
      const passed = stage.activeNode > i;
      const pulsing = stage.activeNode === i + 1;
      wg.setAttribute("class", `storyboard-wire${passed ? " is-passed" : ""}${pulsing ? " is-pulsing" : ""}`);
    });

    hdrTitle.textContent = stage.frameHeader;
    linesHost.replaceChildren();
    stage.lines.forEach((ln, lineIdx) => {
      const row = document.createElement("div");
      const tone = ln.tone ?? "normal";
      row.className = `storyboard-line tone-${tone}`;

      const numEl = document.createElement("span");
      numEl.className = "storyboard-line-num";
      numEl.textContent = String(lineIdx + 1);

      const codeEl = document.createElement("code");
      codeEl.className = "storyboard-line-code";
      codeEl.textContent = ln.code;

      row.append(numEl, codeEl);

      if (ln.badge) {
        const pill = document.createElement("span");
        pill.className = "storyboard-line-pill";
        pill.textContent = ln.badge;
        row.appendChild(pill);
        if (withMotion) {
          animateElement(
            pill,
            [
              { opacity: 0, transform: "translateX(6px) scale(0.95)" },
              { opacity: 1, transform: "translateX(0) scale(1)" },
            ],
            { duration: 260, delay: lineIdx * 55 + 80, easing: EASE_OUT_EXPO, fill: "both" },
            reduced,
          );
        }
      }

      linesHost.appendChild(row);
      if (withMotion) {
        animateElement(
          row,
          [
            { opacity: 0, transform: "translateY(4px)" },
            { opacity: 1, transform: "translateY(0)" },
          ],
          { duration: 220, delay: lineIdx * 55, easing: EASE_OUT_EXPO, fill: "both" },
          reduced,
        );
      }
    });

    captionEl.textContent = pickLocalized(stage.caption, locale);
    if (withMotion) {
      animateElement(
        captionEl,
        [{ opacity: 0.4 }, { opacity: 1 }],
        { duration: 200, easing: EASE_OUT_EXPO },
        reduced,
      );
    }
  };

  const stopLoop = (): void => {
    if (timer !== null) {
      window.clearInterval(timer);
      timer = null;
    }
  };

  const startLoop = (): void => {
    stopLoop();
    if (!playing) return;
    timer = window.setInterval(() => {
      if (!root.isConnected) {
        stopLoop();
        return;
      }
      setStage(((stageIdx + 1) % 3) as 0 | 1 | 2, true);
    }, STAGE_INTERVAL_MS);
  };

  setStage(0, false);
  startLoop();

  return {
    element: root,
    destroy(): void {
      stopLoop();
    },
  };
}
