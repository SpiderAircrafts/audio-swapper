"""audio-swapper のアプリアイコン（SVG）を生成する。

使い方: python scripts/gen-icon.py [出力先]   （既定: assets/icon/icon.svg）

構成（奥から手前の順に強調が強くなる）:
  - 三角:   動画を表す再生マーク。音符の後ろに置く
  - 音符:   旗・棒・符頭の片方の矢印を 1 本の輪郭にしたもの
  - 矢印:   符頭のもう片方の矢印。尻は音符の矢じりの下に潜り、矢じりは棒の上に乗る
符頭の 2 本の矢印（🔄）は 1 つの楕円を芯にし、矢じりは楕円の中心について点対称に置く。
"""
import math
import sys

# ---- 基本の幾何 --------------------------------------------------------------

# 符頭の楕円（中心・半径・傾き）
CX, CY, A, B, R = 118, 168, 48, 37, math.radians(-24)
cR, sR = math.cos(R), math.sin(R)


def rad(d):
    return math.radians(d)


def ell(t, k=1.0):
    """楕円上の点。t はラジアン、k は半径の倍率"""
    x, y = k * A * math.cos(t), k * B * math.sin(t)
    return CX + x * cR - y * sR, CY + x * sR + y * cR


def ell_len(t0, t1, n=200):
    """楕円の t0→t1（度）の弧長"""
    pts = [ell(rad(t0 + (t1 - t0) * i / n)) for i in range(n + 1)]
    return sum(math.hypot(q[0] - p[0], q[1] - p[1]) for p, q in zip(pts, pts[1:]))


def smooth(s):
    return s * s * (3 - 2 * s)


def bez(p0, p1, p2, p3, n=24):
    """3 次ベジェ曲線を折れ線にする"""
    return [((1 - t) ** 3 * p0[0] + 3 * (1 - t) ** 2 * t * p1[0] + 3 * (1 - t) * t * t * p2[0] + t ** 3 * p3[0],
             (1 - t) ** 3 * p0[1] + 3 * (1 - t) ** 2 * t * p1[1] + 3 * (1 - t) * t * t * p2[1] + t ** 3 * p3[1])
            for t in [i / n for i in range(n + 1)]]


def resample(pts, n):
    """折れ線を弧長で等間隔に n 分割し直す"""
    d = [0.0]
    for a, b in zip(pts, pts[1:]):
        d.append(d[-1] + math.hypot(b[0] - a[0], b[1] - a[1]))
    out, j = [], 0
    for i in range(n + 1):
        tgt = d[-1] * i / n
        while j < len(d) - 2 and d[j + 1] < tgt:
            j += 1
        a = (tgt - d[j]) / ((d[j + 1] - d[j]) or 1)
        out.append((pts[j][0] + (pts[j + 1][0] - pts[j][0]) * a, pts[j][1] + (pts[j + 1][1] - pts[j][1]) * a))
    return out


def area(p):
    return sum(p[i][0] * p[(i + 1) % len(p)][1] - p[(i + 1) % len(p)][0] * p[i][1] for i in range(len(p))) / 2


def orient(p, sign):
    """多角形の向きを sign にそろえる。同じ path 内の重なりが nonzero で穴にならないように"""
    return p if (area(p) > 0) == (sign > 0) else p[::-1]


def fmt(v):
    return f"{v:.1f}"


def path(*polys):
    return "".join("M" + "L".join(f"{fmt(x)} {fmt(y)}" for x, y in p) + "Z" for p in polys)


# ---- 輪郭 --------------------------------------------------------------------

def stroke_outline(center, widths):
    """中心線と幅から、帯の左右の縁を作る"""
    left, right = [], []
    n = len(center)
    for i, ((x, y), w) in enumerate(zip(center, widths)):
        a, b = center[max(i - 1, 0)], center[min(i + 1, n - 1)]
        dx, dy = b[0] - a[0], b[1] - a[1]
        l = math.hypot(dx, dy)
        nx, ny = dy / l, -dx / l
        left.append((x + nx * w / 2, y + ny * w / 2))
        right.append((x - nx * w / 2, y - ny * w / 2))
    return left, right


def ell_head_tip_t(t_base, length):
    """矢じりの根元 t_base（度）から楕円に沿って length 進んだ先端の t"""
    t, acc, prev = t_base, 0.0, ell(rad(t_base))
    while acc < length:
        t += 0.25
        cur = ell(rad(t))
        acc += math.hypot(cur[0] - prev[0], cur[1] - prev[1])
        prev = cur
    return t


def ell_head(t_base, length, half_w):
    """楕円に沿う矢じり: 返しは根元の接線に垂直、先端は楕円上。
    接線方向にまっすぐ伸ばすと芯が楕円から外れ、2 本の矢印が 1 つの楕円に見えなくなる。"""
    tip = ell(rad(ell_head_tip_t(t_base, length)))
    bx, by = ell(rad(t_base))
    ax, ay = ell(rad(t_base - 0.5))
    cx, cy = ell(rad(t_base + 0.5))
    dx, dy = cx - ax, cy - ay
    l = math.hypot(dx, dy)
    nx, ny = dy / l, -dx / l
    return (bx + nx * half_w, by + ny * half_w), tip, (bx - nx * half_w, by - ny * half_w)


def ell_band(t_from, t_to, wfun, n=60):
    """楕円に沿う帯の中心線と幅"""
    c, w = [], []
    for i in range(n + 1):
        s = i / n
        c.append(ell(rad(t_from + (t_to - t_from) * s)))
        w.append(wfun(s))
    return c, w


T_R = math.degrees(math.atan2(-B * sR, A * cR))  # 楕円の右端（接線が垂直）: 棒がここにつながる
SX, SY = ell(rad(T_R))
TOP, SW = 22, 24                # 旗の基準の高さ、棒の太さ
HEAD_HALF, HEAD_LEN = 28, 40    # 矢じりの半幅と長さ
B_END = 116                     # 音符側の帯の終わり（＝矢じりの根元）
W_END = 32


def band_w(s):
    return SW + (W_END - SW) * smooth(s)


# 音符: 棒 → 楕円の右端 → 底を回る帯 → 矢じり を 1 本の輪郭にする
stem_c = [(SX, TOP + 40 + (SY - TOP - 40) * i / 24) for i in range(24)]  # 上端は旗に隠れる
arc_c, arc_w = ell_band(T_R, B_END, band_w)
left, right = stroke_outline(stem_c + arc_c, [SW] * 24 + arc_w)
body = left + list(ell_head(B_END, HEAD_LEN, HEAD_HALF)) + right[::-1]
sgn = 1 if area(body) > 0 else -1

# 旗: 棒の上端は丸めず、旗の外周に合わせて削る（頂点は棒の左辺の延長上）
XL = SX - SW / 2
APEX = (XL, TOP - 10)
flag_outer = (bez(APEX, (XL + 26, TOP + 18), (SX + 72, TOP + 44), (SX + 70, TOP + 96))
              + bez((SX + 70, TOP + 96), (SX + 70, TOP + 114), (SX + 64, TOP + 128), (SX + 54, TOP + 138))[1:])
flag_inner = bez((SX + 54, TOP + 138), (SX + 59, TOP + 118), (SX + 58, TOP + 90), (SX - 4, TOP + 72))
flag = flag_outer + flag_inner[1:] + [(XL, TOP + 72)]
body_d = path(body, orient(flag, sgn))

# 矢印: 音符側の帯を 180° 回した位置に置く（尻は音符の矢じりの下から出す）
O_START = B_END + 14
oc, ow = ell_band(O_START, B_END + 180, band_w)
O_HEAD = ell_head(B_END + 180, HEAD_LEN, HEAD_HALF)
left, right = stroke_outline(oc, ow)
other_d = path(left + list(O_HEAD) + right[::-1])
# 棒の上に乗せるため、矢じりの付近だけを音符より手前にもう一度描く
left, right = stroke_outline(oc[-14:], ow[-14:])
other_top_d = path(left + list(O_HEAD) + right[::-1])

# ---- 色 ----------------------------------------------------------------------

TRI, NOTE, ARR = "#BA0000", "#F34E75", "#FF9EEF"   # 三角 < 音符 < 矢印 の順に強調
SHADOW = "#3A0010"
WHITE, BLACK = "#FFFFFF", "#000000"


def hex2rgb(h):
    return [int(h[i:i + 2], 16) for i in (1, 3, 5)]


def mix(c0, c1, a):
    return "#" + "".join(f"{round(x + (y - x) * a):02X}" for x, y in zip(hex2rgb(c0), hex2rgb(c1)))


def color_at(u, stops):
    for (u0, c0), (u1, c1) in zip(stops, stops[1:]):
        if u <= u1:
            return mix(c0, c1, 0 if u1 == u0 else max(0, (u - u0) / (u1 - u0)))
    return stops[-1][1]


def sub_stops(stops, u0, u1):
    """全体の色の指定を、その [u0, u1] を受け持つ部分用に割り当て直す"""
    pts = sorted({u0, u1} | {u for u, _ in stops if u0 < u < u1})
    return [((u - u0) / (u1 - u0), color_at(u, stops)) for u in pts]


# ---- 形に沿うグラデーション -------------------------------------------------
# SVG には形に沿うグラデーションが無いため、細かい色の断片を並べて輪郭のマスクで切り抜く。
# 楕円に沿う部分は中心からの扇形にする（帯に垂直な四角形を並べると、曲がりで扇状に重なって筋が出る）。

def wedges(t0, t1, ufun, stops, n=120, k=2.4, ov=0.35):
    out = []
    for i in range(n):
        ta, tb = t0 + (t1 - t0) * i / n, t0 + (t1 - t0) * (i + 1) / n
        q = [(CX, CY), ell(rad(ta - ov), k), ell(rad(tb + ov), k)]
        out.append(f'<path d="{path(q)}" fill="{color_at(ufun((ta + tb) / 2), stops)}"/>')
    return "".join(out)


def bands_y(y0, y1, x0, x1, ufun, stops, n=40):
    out = []
    for i in range(n):
        ya, yb = y0 + (y1 - y0) * i / n, y0 + (y1 - y0) * (i + 1) / n
        q = [(x0, ya - 0.4), (x1, ya - 0.4), (x1, yb + 0.4), (x0, yb + 0.4)]
        out.append(f'<path d="{path(q)}" fill="{color_at(ufun((ya + yb) / 2), stops)}"/>')
    return "".join(out)


def slices(center, widths, stops, margin, overlap):
    d = [0.0]
    for a, b in zip(center, center[1:]):
        d.append(d[-1] + math.hypot(b[0] - a[0], b[1] - a[1]))
    out = []
    for i in range(len(center) - 1):
        (x0, y0), (x1, y1) = center[i], center[i + 1]
        dx, dy = x1 - x0, y1 - y0
        l = math.hypot(dx, dy) or 1
        ux, uy = dx / l, dy / l
        nx, ny = uy, -ux
        h0, h1 = widths[i] / 2 + margin, widths[i + 1] / 2 + margin
        x0, y0, x1, y1 = x0 - ux * overlap, y0 - uy * overlap, x1 + ux * overlap, y1 + uy * overlap
        q = [(x0 + nx * h0, y0 + ny * h0), (x1 + nx * h1, y1 + ny * h1),
             (x1 - nx * h1, y1 - ny * h1), (x0 - nx * h0, y0 - ny * h0)]
        out.append(f'<path d="{path(q)}" fill="{color_at((d[i] + d[i + 1]) / 2 / d[-1], stops)}"/>')
    return "".join(out)


# 音符: 旗の先 → 旗に沿って付け根 → 棒 → 符頭の帯 → 矢じりの先 の順に、暗→基準色→白む
o_r, i_r = resample(flag_outer, 90), resample(flag_inner[::-1], 90)
flag_c = [((a[0] + b[0]) / 2, (a[1] + b[1]) / 2) for a, b in zip(o_r, i_r)][::-1]
flag_w = [math.hypot(a[0] - b[0], a[1] - b[1]) for a, b in zip(o_r, i_r)][::-1]
L_flag = sum(math.hypot(b[0] - a[0], b[1] - a[1]) for a, b in zip(flag_c, flag_c[1:]))
Y_ROOT = flag_c[-1][1]          # 旗の付け根の高さ。棒の色はここから進める（ずらすと付け根に境目が出る）
L_stem = SY - Y_ROOT
t_btip = ell_head_tip_t(B_END, HEAD_LEN)
L_note = L_flag + L_stem + ell_len(T_R, t_btip)
NOTE_STOPS = [(0, mix(NOTE, TRI, 0.75)), (0.3, NOTE), (0.8, mix(NOTE, WHITE, 0.12)), (1, mix(NOTE, WHITE, 0.6))]
uf = L_flag / L_note
note_fill = (
    wedges(T_R, t_btip, lambda t: (L_flag + L_stem + ell_len(T_R, t, 40)) / L_note, NOTE_STOPS)
    # 棒の帯は継ぎ目の少し下まで伸ばし、最初の扇形との間に隙間を残さない
    + bands_y(TOP - 10, SY + 12, SX - SW / 2 - 4, SX + SW / 2 + 4,
              lambda y: (L_flag + max(0, y - Y_ROOT)) / L_note, NOTE_STOPS)
    # 旗は最後に重ねる（棒の断片が旗側にはみ出すと付け根に境目が出る）
    + slices(flag_c, flag_w, sub_stops(NOTE_STOPS, 0, uf), margin=6, overlap=0.6))

# 矢印: 潜っている尻は暗く、音符の矢じりの下から出たところで一気に明るく、先端は白む
t_otip = ell_head_tip_t(B_END + 180, HEAD_LEN)
L_o = ell_len(O_START, t_otip)
u_emerge = ell_len(O_START, t_btip) / L_o
ARR_STOPS = [(0, mix(ARR, NOTE, 0.8)), (u_emerge, mix(ARR, NOTE, 0.45)), (u_emerge + 0.12, ARR),
             (0.78, mix(ARR, WHITE, 0.2)), (1, mix(ARR, WHITE, 0.8))]
arr_fill = wedges(O_START, t_otip, lambda t: ell_len(O_START, t, 40) / L_o, ARR_STOPS, n=160)

# ---- 出力 --------------------------------------------------------------------

TRI_D = "M38 40L38 188L170 114Z"


def mask(id_, d):
    # 輪郭は stroke 4 の丸い角まで含めたいので clipPath（stroke を無視する）ではなく mask にする。
    # 矢じりの影も clipPath で切り抜くと、Chrome では棒の左縁に明るい帯が出た

    return (f'<mask id="{id_}" maskUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">'
            f'<path d="{d}" fill="#fff" stroke="#fff" stroke-width="4" stroke-linejoin="round"/></mask>')


svg = f"""<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 256 256" width="256" height="256">
  <title>audio-swapper</title>
  <!-- scripts/gen-icon.py で生成。直接編集しない -->
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0" stop-color="{mix(TRI, WHITE, 0.18)}"/><stop offset="0.45" stop-color="{TRI}"/><stop offset="1" stop-color="{mix(TRI, BLACK, 0.38)}"/>
    </linearGradient>
    <filter id="sh" x="-20%" y="-20%" width="140%" height="140%">
      <feDropShadow dx="2" dy="6" stdDeviation="6" flood-color="{SHADOW}" flood-opacity="0.38"/>
    </filter>
    <filter id="shonly" x="-30%" y="-30%" width="160%" height="160%">
      <feGaussianBlur in="SourceAlpha" stdDeviation="3"/><feOffset dx="2" dy="3" result="b"/>
      <feFlood flood-color="{SHADOW}" flood-opacity="0.4"/><feComposite in2="b" operator="in"/>
    </filter>
    {mask("m_body", body_d)}
    {mask("m_other", other_d)}
    {mask("m_other_top", other_top_d)}
    <g id="note_fill">{note_fill}</g>
    <g id="arr_fill">{arr_fill}</g>
  </defs>
  <path d="{TRI_D}" fill="url(#bg)" stroke="url(#bg)" stroke-width="40" stroke-linejoin="round"/>
  <path d="{other_d}" fill="{ARR}" stroke="{ARR}" stroke-width="4" stroke-linejoin="round" filter="url(#sh)"/>
  <g mask="url(#m_other)"><use xlink:href="#arr_fill"/></g>
  <path d="{body_d}" fill="{NOTE}" stroke="{NOTE}" stroke-width="4" stroke-linejoin="round" filter="url(#sh)"/>
  <g mask="url(#m_body)"><use xlink:href="#note_fill"/></g>
  <g mask="url(#m_body)"><path d="{other_top_d}" fill="#000" filter="url(#shonly)"/></g>
  <g mask="url(#m_other_top)"><use xlink:href="#arr_fill"/></g>
</svg>
"""

out = sys.argv[1] if len(sys.argv) > 1 else "assets/icon/icon.svg"
with open(out, "w", encoding="utf-8", newline="\n") as fp:
    fp.write(svg)
