// 最初の画面の2本の波形を描き、音源の波形を元の動画の音声に揃える（ページで唯一の動き）
(() => {
  const BARS = 180;

  // 同じ種から同じ並びを作る（2本の波形を同じ形にするため）
  const random = (seed) => () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  };

  for (const svg of document.querySelectorAll(".wave")) {
    const next = random(Number(svg.dataset.seed) || 1);
    svg.setAttribute("viewBox", `0 0 ${BARS} 100`);
    svg.setAttribute("preserveAspectRatio", "none");
    let bars = "";
    for (let i = 0; i < BARS; i++) {
      // 拍のようなうねりに細かな揺れを足す
      const beat = 0.55 + 0.45 * Math.abs(Math.sin(i / 7));
      const height = Math.max(6, 88 * beat * (0.45 + 0.55 * next()));
      bars += `<rect x="${i + 0.2}" y="${(100 - height) / 2}" width="0.6" height="${height}"/>`;
    }
    svg.innerHTML = bars;
  }

  // 手順3の矢印：完成画面の動画の中央から、ドロップ欄の中央へ。始まりは細く、先へ向かって太くなる
  const drag = document.querySelector(".drag");
  const drawArrow = () => {
    // ダーク用とライト用のうち、表示しているほうを測る
    const app = [...drag.querySelectorAll(".drag-app")].find((el) => el.offsetParent !== null);
    if (!app) return;
    const zone = drag.querySelector(".dropzone");
    const ghost = drag.querySelector(".drag-ghost");
    const path = drag.querySelector(".drag-arrow path");
    const box = drag.getBoundingClientRect();
    const a = app.getBoundingClientRect();
    const z = zone.getBoundingClientRect();
    // 始点は完成画面のスクリーンショットに対する割合で決める（画像の大きさが変わっても同じ所を指す）。
    // 動画（スクリーンショットの 18〜82% x 15〜67%）の中央より少し左下
    const START = { x: 0.42, y: 0.5 };
    const start = { x: a.left - box.left + a.width * START.x, y: a.top - box.top + a.height * START.y };
    const end = { x: z.left - box.left + z.width * 0.5, y: z.top - box.top + z.height * 0.5 };
    // 上へふくらむ曲線（2次ベジェ）
    const ctrl = { x: (start.x + end.x) / 2, y: Math.min(start.y, end.y) - box.height * 0.42 };
    const at = (t) => ({
      x: (1 - t) ** 2 * start.x + 2 * (1 - t) * t * ctrl.x + t * t * end.x,
      y: (1 - t) ** 2 * start.y + 2 * (1 - t) * t * ctrl.y + t * t * end.y,
    });
    const scale = box.width / 700;
    const head = 44 * scale;      // 矢じりの長さ
    const maxWidth = 36 * scale;  // 軸の一番太いところ（矢じりの手前）
    // 矢じりの手前まで軸を描く（終点から矢じりの長さだけ戻った位置を探す）
    let tEnd = 1;
    while (tEnd > 0 && Math.hypot(at(tEnd).x - end.x, at(tEnd).y - end.y) < head) tEnd -= 0.005;
    const left = [];
    const right = [];
    const STEPS = 48;
    for (let i = 0; i <= STEPS; i++) {
      const t = (tEnd * i) / STEPS;
      const p = at(t);
      const q = at(Math.min(t + 0.01, 1));
      const len = Math.hypot(q.x - p.x, q.y - p.y) || 1;
      const nx = -(q.y - p.y) / len;
      const ny = (q.x - p.x) / len;
      const w = (0.6 + (maxWidth - 0.6) * (i / STEPS)) / 2;
      left.push(`${p.x + nx * w},${p.y + ny * w}`);
      right.unshift(`${p.x - nx * w},${p.y - ny * w}`);
    }
    // 矢じり
    const base = at(tEnd);
    const dx = end.x - base.x;
    const dy = end.y - base.y;
    const len = Math.hypot(dx, dy) || 1;
    const nx = -dy / len;
    const ny = dx / len;
    const half = maxWidth * 0.95;
    const headPoints = [
      `${base.x + nx * half},${base.y + ny * half}`,
      `${end.x},${end.y}`,
      `${base.x - nx * half},${base.y - ny * half}`,
    ];
    path.setAttribute("d", `M${left.join(" L")} L${headPoints.join(" L")} L${right.join(" L")} Z`);
    // ドラッグ中のサムネイルは、矢印の途中に乗せる
    const mid = at(0.45);
    ghost.style.left = `${mid.x}px`;
    ghost.style.top = `${mid.y}px`;
  };
  if (drag) {
    drawArrow();
    window.addEventListener("resize", drawArrow);
    // 配色が変わるとスクリーンショットが入れ替わるため、描き直す
    matchMedia("(prefers-color-scheme: light)").addEventListener("change", drawArrow);
    for (const img of drag.querySelectorAll("img")) img.addEventListener("load", drawArrow);
  }

  const tracks = document.querySelector(".tracks");
  if (tracks) {
    requestAnimationFrame(() => requestAnimationFrame(() => tracks.classList.add("aligned")));
  }
})();
