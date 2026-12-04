"""audio-swapper のアプリアイコン（SVG）を生成する。

使い方: python scripts/gen-icon.py [出力先のフォルダ]   （既定: assets/icon）
  icon.svg        通常版（40px 以上）
  icon-small.svg  簡略版（32px 以下）。影をなくし、線を太く、符頭の穴を大きくする

構成（奥から手前の順に強調が強くなる）:
  - 三角:   動画を表す再生マーク。音符の後ろに置く
  - 音符:   旗・棒・符頭の片方の矢印を 1 本の輪郭にしたもの
  - 矢印:   符頭のもう片方の矢印。尻は音符の矢じりの下に潜り、矢じりは棒の上に乗る
符頭の 2 本の矢印（🔄）は 1 つの楕円を芯にし、矢じりは楕円の中心について点対称に置く。
"""
import math
import pathlib
import sys

# 形の設定。flag_* は旗の外周・内周のベジェの制御点で、棒の中心 SX と基準の高さ TOP からのずれ
# （flag_outer の最初の点の x だけは棒の左辺からのずれ）
NORMAL = dict(
    ellipse=(118, 168, 48, 37), stem_w=24, band_end_w=32, head_half=28, head_len=40,
    flag_outer=[(26, 18), (72, 44), (70, 96), (70, 114), (64, 128), (54, 138)],
    flag_inner=[(54, 138), (59, 118), (58, 90), (-4, 72)],
    shadow=True, whiten=(0.6, 0.8), snap=None,
)
# 簡略版: 符頭の穴がつぶれないよう楕円を大きくし、帯と矢じりの返しは穴に食い込まない太さにする。
# 16px で棒の縁が画素の境目にそろうよう、楕円の位置を 16 単位（＝1px）の格子に合わせる
SMALL = dict(
    ellipse=(114, 164, 60, 46), stem_w=32, band_end_w=32, head_half=30, head_len=40,
    flag_outer=[(26, 18), (72, 40), (72, 92), (72, 108), (68, 120), (60, 128)],
    flag_inner=[(60, 128), (58, 112), (52, 92), (-4, 80)],
    shadow=False, whiten=(0.4, 0.8), snap=16,
)

TRI, NOTE, ARR = "#BA0000", "#F34E75", "#FF9EEF"   # 三角 < 音符 < 矢印 の順に強調
SHADOW = "#3A0010"
WHITE, BLACK = "#FFFFFF", "#000000"
TRI_D = "M38 40L38 188L170 114Z"
TOP = 22                # 旗の基準の高さ
B_END = 116             # 音符側の帯の終わり（＝矢じりの根元）の楕円上の角度


# ---- 汎用 --------------------------------------------------------------------

def rad(d):
    return math.radians(d)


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


def polyline_len(pts):
    return sum(math.hypot(b[0] - a[0], b[1] - a[1]) for a, b in zip(pts, pts[1:]))


def area(p):
    return sum(p[i][0] * p[(i + 1) % len(p)][1] - p[(i + 1) % len(p)][0] * p[i][1] for i in range(len(p))) / 2


def orient(p, sign):
    """多角形の向きを sign にそろえる。同じ path 内の重なりが nonzero で穴にならないように"""
    return p if (area(p) > 0) == (sign > 0) else p[::-1]


def fmt(v):
    return f"{v:.1f}"


def path(*polys):
    return "".join("M" + "L".join(f"{fmt(x)} {fmt(y)}" for x, y in p) + "Z" for p in polys)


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


# ---- 色 ----------------------------------------------------------------------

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


def mask(id_, d):
    # 輪郭は stroke 4 の丸い角まで含めたいので clipPath（stroke を無視する）ではなく mask にする。
    # 矢じりの影も clipPath で切り抜くと、Chrome では棒の左縁に明るい帯が出た
    return (f'<mask id="{id_}" maskUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">'
            f'<path d="{d}" fill="#fff" stroke="#fff" stroke-width="4" stroke-linejoin="round"/></mask>')


# ---- 生成 --------------------------------------------------------------------

def generate(cfg):
    CX, CY, A, B = cfg["ellipse"]
    R = rad(-24)
    cR, sR = math.cos(R), math.sin(R)
    SW, W_END = cfg["stem_w"], cfg["band_end_w"]
    HEAD_HALF, HEAD_LEN = cfg["head_half"], cfg["head_len"]

    def ell(t, k=1.0):
        """符頭の楕円上の点。t はラジアン、k は半径の倍率"""
        x, y = k * A * math.cos(t), k * B * math.sin(t)
        return CX + x * cR - y * sR, CY + x * sR + y * cR

    def ell_len(t0, t1, n=200):
        """楕円の t0→t1（度）の弧長"""
        return polyline_len([ell(rad(t0 + (t1 - t0) * i / n)) for i in range(n + 1)])

    def ell_head_tip_t(t_base, length):
        """矢じりの根元 t_base（度）から楕円に沿って length 進んだ先端の t"""
        t, acc, prev = t_base, 0.0, ell(rad(t_base))
        while acc < length:
            t += 0.25
            cur = ell(rad(t))
            acc += math.hypot(cur[0] - prev[0], cur[1] - prev[1])
            prev = cur
        return t

    def ell_head(t_base):
        """楕円に沿う矢じり: 返しは根元の接線に垂直、先端は楕円上。
        接線方向にまっすぐ伸ばすと芯が楕円から外れ、2 本の矢印が 1 つの楕円に見えなくなる。"""
        tip = ell(rad(ell_head_tip_t(t_base, HEAD_LEN)))
        bx, by = ell(rad(t_base))
        ax, ay = ell(rad(t_base - 0.5))
        cx, cy = ell(rad(t_base + 0.5))
        dx, dy = cx - ax, cy - ay
        l = math.hypot(dx, dy)
        nx, ny = dy / l, -dx / l
        return (bx + nx * HEAD_HALF, by + ny * HEAD_HALF), tip, (bx - nx * HEAD_HALF, by - ny * HEAD_HALF)

    def ell_band(t_from, t_to, n=60):
        """楕円に沿う帯の中心線と幅"""
        c = [ell(rad(t_from + (t_to - t_from) * i / n)) for i in range(n + 1)]
        w = [SW + (W_END - SW) * smooth(i / n) for i in range(n + 1)]
        return c, w

    def wedges(t0, t1, ufun, stops, n=120, k=2.4, ov=0.35):
        # 楕円に沿う部分は中心からの扇形で塗る（帯に垂直な四角形を並べると、曲がりで扇状に重なって筋が出る）
        out = []
        for i in range(n):
            ta, tb = t0 + (t1 - t0) * i / n, t0 + (t1 - t0) * (i + 1) / n
            q = [(CX, CY), ell(rad(ta - ov), k), ell(rad(tb + ov), k)]
            out.append(f'<path d="{path(q)}" fill="{color_at(ufun((ta + tb) / 2), stops)}"/>')
        return "".join(out)

    # 音符: 棒 → 楕円の右端（接線が垂直）→ 底を回る帯 → 矢じり を 1 本の輪郭にする
    T_R = math.degrees(math.atan2(-B * sR, A * cR))
    SX, SY = ell(rad(T_R))
    if cfg["snap"]:
        g = cfg["snap"]
        CX += round((SX - SW / 2) / g) * g - (SX - SW / 2)
        SX, SY = ell(rad(T_R))
    stem_c = [(SX, TOP + 40 + (SY - TOP - 40) * i / 24) for i in range(24)]  # 上端は旗に隠れる
    arc_c, arc_w = ell_band(T_R, B_END)
    left, right = stroke_outline(stem_c + arc_c, [SW] * 24 + arc_w)
    body = left + list(ell_head(B_END)) + right[::-1]
    sgn = 1 if area(body) > 0 else -1

    # 旗: 棒の上端は丸めず、旗の外周に合わせて削る（頂点は棒の左辺の延長上）
    XL = SX - SW / 2
    APEX = (XL, TOP - 10)
    fo = [(SX + dx, TOP + dy) for dx, dy in cfg["flag_outer"]]
    fi = [(SX + dx, TOP + dy) for dx, dy in cfg["flag_inner"]]
    # 最初の制御点だけは頂点（棒の左辺）からのずれ。棒の太さが変わっても旗の立ち上がりの角度を保つ
    first = (XL + cfg["flag_outer"][0][0], fo[0][1])
    flag_outer = bez(APEX, first, fo[1], fo[2]) + bez(fo[2], fo[3], fo[4], fo[5])[1:]
    flag_inner = bez(*fi)
    flag = flag_outer + flag_inner[1:] + [(XL, fi[-1][1])]
    body_d = path(body, orient(flag, sgn))

    # 矢印: 音符側の帯を 180° 回した位置に置く（尻は音符の矢じりの下から出す）
    O_START = B_END + 14
    oc, ow = ell_band(O_START, B_END + 180)
    o_head = ell_head(B_END + 180)
    left, right = stroke_outline(oc, ow)
    other_d = path(left + list(o_head) + right[::-1])
    # 棒の上に乗せるため、矢じりの付近だけを音符より手前にもう一度描く
    left, right = stroke_outline(oc[-14:], ow[-14:])
    other_top_d = path(left + list(o_head) + right[::-1])

    # ---- 形に沿うグラデーション
    # SVG には形に沿うグラデーションが無いため、細かい色の断片を並べて輪郭のマスクで切り抜く。

    # 音符: 旗の先 → 旗に沿って付け根 → 棒 → 符頭の帯 → 矢じりの先 の順に、暗→基準色→白む
    o_r, i_r = resample(flag_outer, 90), resample(flag_inner[::-1], 90)
    flag_c = [((a[0] + b[0]) / 2, (a[1] + b[1]) / 2) for a, b in zip(o_r, i_r)][::-1]
    flag_w = [math.hypot(a[0] - b[0], a[1] - b[1]) for a, b in zip(o_r, i_r)][::-1]
    L_flag = polyline_len(flag_c)
    Y_ROOT = flag_c[-1][1]      # 旗の付け根の高さ。棒の色はここから進める（ずらすと付け根に境目が出る）
    L_stem = SY - Y_ROOT
    t_btip = ell_head_tip_t(B_END, HEAD_LEN)
    L_note = L_flag + L_stem + ell_len(T_R, t_btip)
    note_stops = [(0, mix(NOTE, TRI, 0.75)), (0.3, NOTE), (0.8, mix(NOTE, WHITE, 0.12)), (1, mix(NOTE, WHITE, cfg["whiten"][0]))]
    uf = L_flag / L_note
    note_fill = (
        wedges(T_R, t_btip, lambda t: (L_flag + L_stem + ell_len(T_R, t, 40)) / L_note, note_stops)
        # 棒の帯は継ぎ目の少し下まで伸ばし、最初の扇形との間に隙間を残さない
        + bands_y(TOP - 10, SY + 12, SX - SW / 2 - 4, SX + SW / 2 + 4,
                  lambda y: (L_flag + max(0, y - Y_ROOT)) / L_note, note_stops)
        # 旗は最後に重ねる（棒の断片が旗側にはみ出すと付け根に境目が出る）
        + slices(flag_c, flag_w, sub_stops(note_stops, 0, uf), margin=6, overlap=0.6))

    # 矢印: 潜っている尻は暗く、音符の矢じりの下から出たところで一気に明るく、先端は白む
    t_otip = ell_head_tip_t(B_END + 180, HEAD_LEN)
    L_o = ell_len(O_START, t_otip)
    u_emerge = ell_len(O_START, t_btip) / L_o
    arr_stops = [(0, mix(ARR, NOTE, 0.8)), (u_emerge, mix(ARR, NOTE, 0.45)), (u_emerge + 0.12, ARR),
                 (0.78, mix(ARR, WHITE, 0.2)), (1, mix(ARR, WHITE, cfg["whiten"][1]))]
    arr_fill = wedges(O_START, t_otip, lambda t: ell_len(O_START, t, 40) / L_o, arr_stops, n=160)

    # 小さいサイズではぼかした影が濁りになるため、簡略版は影を付けない
    sh = ' filter="url(#sh)"' if cfg["shadow"] else ""
    top_shadow = (f'<g mask="url(#m_body)"><path d="{other_top_d}" fill="#000" filter="url(#shonly)"/></g>'
                  if cfg["shadow"] else "")
    return f"""<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 256 256" width="256" height="256">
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
  <path d="{other_d}" fill="{ARR}" stroke="{ARR}" stroke-width="4" stroke-linejoin="round"{sh}/>
  <g mask="url(#m_other)"><use xlink:href="#arr_fill"/></g>
  <path d="{body_d}" fill="{NOTE}" stroke="{NOTE}" stroke-width="4" stroke-linejoin="round"{sh}/>
  <g mask="url(#m_body)"><use xlink:href="#note_fill"/></g>
  {top_shadow}
  <g mask="url(#m_other_top)"><use xlink:href="#arr_fill"/></g>
</svg>
"""


def main():
    out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "assets/icon")
    for name, cfg in [("icon.svg", NORMAL), ("icon-small.svg", SMALL)]:
        with open(out / name, "w", encoding="utf-8", newline="\n") as fp:
            fp.write(generate(cfg))


if __name__ == "__main__":
    main()
