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

  const tracks = document.querySelector(".tracks");
  if (tracks) {
    requestAnimationFrame(() => requestAnimationFrame(() => tracks.classList.add("aligned")));
  }
})();
