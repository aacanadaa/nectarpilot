#!/usr/bin/env python3
"""Generate clean-room original NectarPilot amber honeycomb icons.

Pure Python standard library only (struct + zlib). No third-party assets,
fonts, or image libraries are used. The artwork is drawn analytically from
scratch: a rounded dark-amber tile with a golden seven-cell honeycomb emblem.

Outputs (under crates/nectarpilot-desktop/icons/):
  icon.png           512x512 RGBA master
  128x128@2x.png     256x256 RGBA
  128x128.png        128x128 RGBA
  32x32.png          32x32 RGBA
  tray-32x32.rgba    32x32 raw RGBA bytes (embedded for the system tray)
  icon.ico           multi-size icon (16, 32, 48, 64, 128 BMP + 256 PNG)
"""

from __future__ import annotations

import math
import os
import struct
import zlib

ICON_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "icons")

SQRT3_2 = math.sqrt(3.0) / 2.0

# Amber / honey palette (RGB tuples).
BG_TOP = (43, 25, 8)
BG_BOTTOM = (18, 10, 4)
BORDER = (233, 166, 43)
GOLD_TOP = (255, 226, 122)
GOLD_BOTTOM = (246, 166, 35)
AMB_TOP = (255, 210, 74)
AMB_BOTTOM = (227, 138, 18)
DEEP_TOP = (247, 186, 52)
DEEP_BOTTOM = (204, 116, 12)
GAP = (35, 18, 5)
NUCLEUS = (255, 236, 150)


def clamp01(v: float) -> float:
    return 0.0 if v < 0.0 else 1.0 if v > 1.0 else v


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    t = clamp01((x - edge0) / (edge1 - edge0))
    return t * t * (3.0 - 2.0 * t)


def lerp_rgb(a, b, t: float):
    return (
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    )


def over(dst, src, alpha: float):
    """Composite straight-alpha RGB src over premultiplied-less dst RGBA."""
    sr, sg, sb = src
    dr, dg, db, da = dst
    sa = alpha + da * (1.0 - alpha)
    if sa <= 1e-9:
        return (0.0, 0.0, 0.0, 0.0)
    out_a = sa
    out_r = (sr * alpha + dr * da * (1.0 - alpha)) / sa
    out_g = (sg * alpha + dg * da * (1.0 - alpha)) / sa
    out_b = (sb * alpha + db * da * (1.0 - alpha)) / sa
    return (out_r, out_g, out_b, out_a)


def sd_rounded_box(px: float, py: float, cx: float, cy: float, hw: float, hh: float, r: float) -> float:
    qx = abs(px - cx) - (hw - r)
    qy = abs(py - cy) - (hh - r)
    ax = max(qx, 0.0)
    ay = max(qy, 0.0)
    return math.hypot(ax, ay) + min(max(qx, qy), 0.0) - r


def sd_hexagon(px: float, py: float, cx: float, cy: float, see_radius: float) -> float:
    """Pointy-top regular hexagon, see_radius = center-to-vertex distance."""
    apothem = see_radius * SQRT3_2
    ax = abs(px - cx)
    ay = abs(py - cy)
    return max(ax, 0.5 * ax + SQRT3_2 * ay) - apothem


def render_master(size: int = 512):
    """Render the 512x512 master icon as a list of RGBA float tuples."""
    pixels = []
    cx = cy = size * 0.5
    scale = size / 512.0

    # Seven-cell honeycomb cluster geometry (pointy-top cells).
    cell_radius = 76.0 * scale
    neighbor_dist = math.sqrt(3.0) * cell_radius
    cells = []
    # Back-to-front: outer ring first, center last.
    outer_centers = []
    for i in range(6):
        angle = math.radians(60.0 * i + 30.0)
        outer_centers.append((cx + neighbor_dist * math.cos(angle), cy + neighbor_dist * math.sin(angle)))
    # Slightly vary radii / tones of the outer ring for a subtle lit-from-above look.
    for idx in sorted(range(6), key=lambda i: outer_centers[i][1]):
        ox, oy = outer_centers[idx]
        cells.append((ox, oy, cell_radius, idx))
    cells.append((cx, cy, cell_radius * 1.03, 6))

    for py in range(size):
        fy = py + 0.5
        for px in range(size):
            fx = px + 0.5

            # Transparent outside the rounded tile.
            tile_sdf = sd_rounded_box(fx, fy, cx, cy, 240.0 * scale, 240.0 * scale, 108.0 * scale)
            tile_cov = clamp01(0.5 - tile_sdf)
            if tile_cov <= 0.0:
                pixels.append((0.0, 0.0, 0.0, 0.0))
                continue

            # Background vertical gradient with a soft warm top glow.
            gy = clamp01(fy / size)
            bg = lerp_rgb(BG_TOP, BG_BOTTOM, gy)
            glow = max(0.0, 1.0 - math.hypot(fx - size * 0.35, fy - size * 0.22) / (size * 0.62))
            bg = lerp_rgb(bg, (92, 54, 14), 0.35 * glow * glow)
            color = (bg[0], bg[1], bg[2], 1.0)

            # Subtle inner amber border ring.
            border_sdf = abs(tile_sdf + 15.0 * scale) - 4.5 * scale
            border_cov = clamp01(0.5 - border_sdf) * 0.85
            if border_cov > 0.0:
                color = over(color, BORDER, border_cov)

            # Soft warm halo behind the honeycomb.
            halo = clamp01(1.0 - math.hypot(fx - cx, fy - cy) / (205.0 * scale))
            halo_cov = 0.22 * halo * halo
            if halo_cov > 0.0:
                color = over(color, (240, 165, 38), halo_cov)

            # Draw each honeycomb cell: dark gap outline then amber gradient fill.
            for (ox, oy, radius, idx) in cells:
                gap_sdf = sd_hexagon(fx, fy, ox, oy, radius + 10.0 * scale)
                if gap_sdf < 1.0 * scale:
                    gap_cov = clamp01(0.5 - gap_sdf)
                    color = over(color, GAP, gap_cov)
                cell_sdf = sd_hexagon(fx, fy, ox, oy, radius)
                if cell_sdf < 1.0 * scale:
                    cell_cov = clamp01(0.5 - cell_sdf)
                    local_t = clamp01((fy - (oy - radius)) / (2.0 * radius))
                    local_t = 0.25 + 0.75 * local_t
                    if idx == 6:
                        top, bottom = GOLD_TOP, GOLD_BOTTOM
                    elif idx % 2 == 0:
                        top, bottom = AMB_TOP, AMB_BOTTOM
                    else:
                        top, bottom = DEEP_TOP, DEEP_BOTTOM
                    fill = lerp_rgb(top, bottom, local_t)
                    # Bright bevel highlight along the upper-left interior.
                    bevel = clamp01(1.0 - abs(cell_sdf + 6.0 * scale) / (5.0 * scale))
                    fill = lerp_rgb(fill, (255, 244, 190), 0.28 * bevel * (1.0 - local_t * 0.6))
                    color = over(color, fill, cell_cov)

            # Center cell nucleus: dark inset ring with a glowing nectar core.
            hole_sdf = sd_hexagon(fx, fy, cx, cy, cell_radius * 0.56)
            if hole_sdf < 1.0 * scale:
                hole_cov = clamp01(0.5 - hole_sdf)
                color = over(color, (51, 27, 6), hole_cov)
            core_d = math.hypot(fx - cx, fy - cy)
            core_r = cell_radius * 0.30
            core_cov = clamp01(0.5 + (core_r - core_d))
            if core_cov > 0.0:
                core_t = clamp01((fy - (cy - core_r)) / (2.0 * core_r))
                core = lerp_rgb((255, 247, 196), NUCLEUS, core_t)
                color = over(color, core, core_cov)
            # Tiny specular glint on the nectar core.
            glint_d = math.hypot(fx - (cx - core_r * 0.32), fy - (cy - core_r * 0.34))
            glint_r = max(1.0 * scale, core_r * 0.22)
            if glint_d < glint_r:
                glint_cov = clamp01(0.5 + (glint_r - glint_d)) * 0.9
                color = over(color, (255, 255, 255), glint_cov)

            alpha = tile_cov * color[3]
            pixels.append((color[0], color[1], color[2], alpha))
    return pixels


def _axis_spans(src: int, dst: int):
    spans = []
    scale = src / dst
    for d in range(dst):
        start = d * scale
        end = (d + 1) * scale
        lo = int(math.floor(start))
        hi = min(src - 1, int(math.ceil(end)) - 1)
        weights = []
        for s in range(lo, hi + 1):
            overlap = min(end, s + 1.0) - max(start, float(s))
            if overlap > 0.0:
                weights.append((s, overlap))
        spans.append(weights)
    return spans


def resample_rgba(pixels, src_size: int, dst_size: int):
    """Area-weighted box resample of straight RGBA floats to 8-bit RGBA."""
    if src_size == dst_size:
        return [
            (
                int(round(clamp01(r / 255.0) * 255.0)),
                int(round(clamp01(g / 255.0) * 255.0)),
                int(round(clamp01(b / 255.0) * 255.0)),
                int(round(clamp01(a) * 255.0)),
            )
            for (r, g, b, a) in pixels
        ]
    x_spans = _axis_spans(src_size, dst_size)
    y_spans = _axis_spans(src_size, dst_size)
    out = []
    for dy in range(dst_size):
        yw = y_spans[dy]
        for dx in range(dst_size):
            xw = x_spans[dx]
            sr = sg = sb = sa = total = 0.0
            for (sy, wy) in yw:
                row = sy * src_size
                for (sx, wx) in xw:
                    r, g, b, a = pixels[row + sx]
                    w = wx * wy
                    total += w
                    # Accumulate premultiplied color to avoid dark fringes.
                    sr += r * a * w
                    sg += g * a * w
                    sb += b * a * w
                    sa += a * w
            if sa <= 1e-9 or total <= 0.0:
                out.append((0, 0, 0, 0))
            else:
                out.append(
                    (
                        int(round(clamp01(sr / sa / 255.0) * 255.0)),
                        int(round(clamp01(sg / sa / 255.0) * 255.0)),
                        int(round(clamp01(sb / sa / 255.0) * 255.0)),
                        int(round(clamp01(sa / total) * 255.0)),
                    )
                )
    return out


def png_chunk(kind: bytes, data: bytes) -> bytes:
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)


def encode_png(rgba, width: int, height: int) -> bytes:
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # filter type 0 (None)
        base = y * width
        for x in range(width):
            r, g, b, a = rgba[base + x]
            raw.extend((r & 0xFF, g & 0xFF, b & 0xFF, a & 0xFF))
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", ihdr)
        + png_chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + png_chunk(b"IEND", b"")
    )


def encode_ico_png_entry(rgba, size: int) -> bytes:
    return encode_png(rgba, size, size)


def encode_ico_bmp_entry(rgba, size: int) -> bytes:
    """32-bit BGRA DIB entry with AND mask (bottom-up rows)."""
    xor_rows = bytearray()
    for y in range(size - 1, -1, -1):
        base = y * size
        for x in range(size):
            r, g, b, a = rgba[base + x]
            xor_rows.extend((b, g, r, a))
    and_stride = ((size + 31) // 32) * 4
    and_mask = bytes(and_stride * size)  # all zero bits: rely on 32-bit alpha
    header = struct.pack(
        "<IiiHHIIiiII",
        40,
        size,
        size * 2,
        1,
        32,
        0,
        len(xor_rows) + len(and_mask),
        0,
        0,
        0,
        0,
    )
    return header + bytes(xor_rows) + and_mask


def encode_ico(entries) -> bytes:
    """entries: list of (size, image_bytes)."""
    header = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    directory = bytearray()
    blobs = bytearray()
    for size, blob in entries:
        w = 0 if size >= 256 else size
        h = 0 if size >= 256 else size
        directory.extend(struct.pack("<BBBBHHII", w, h, 0, 0, 1, 32, len(blob), offset))
        blobs.extend(blob)
        offset += len(blob)
    return header + bytes(directory) + bytes(blobs)


def write_file(name: str, data: bytes) -> None:
    path = os.path.join(ICON_DIR, name)
    with open(path, "wb") as handle:
        handle.write(data)
    print(f"wrote {os.path.normpath(path)} ({len(data)} bytes)")


def main() -> None:
    os.makedirs(ICON_DIR, exist_ok=True)
    master = render_master(512)

    rgba_512 = resample_rgba(master, 512, 512)
    rgba_256 = resample_rgba(master, 512, 256)
    rgba_128 = resample_rgba(master, 512, 128)
    rgba_64 = resample_rgba(master, 512, 64)
    rgba_48 = resample_rgba(master, 512, 48)
    rgba_32 = resample_rgba(master, 512, 32)
    rgba_16 = resample_rgba(master, 512, 16)

    write_file("icon.png", encode_png(rgba_512, 512, 512))
    write_file("128x128@2x.png", encode_png(rgba_256, 256, 256))
    write_file("128x128.png", encode_png(rgba_128, 128, 128))
    write_file("32x32.png", encode_png(rgba_32, 32, 32))

    # Raw RGBA bytes for the Tauri tray icon (no image decoder needed).
    tray_bytes = bytearray()
    for (r, g, b, a) in rgba_32:
        tray_bytes.extend((r, g, b, a))
    write_file("tray-32x32.rgba", bytes(tray_bytes))

    ico_entries = [
        (16, encode_ico_bmp_entry(rgba_16, 16)),
        (32, encode_ico_bmp_entry(rgba_32, 32)),
        (48, encode_ico_bmp_entry(rgba_48, 48)),
        (64, encode_ico_bmp_entry(rgba_64, 64)),
        (128, encode_ico_bmp_entry(rgba_128, 128)),
        (256, encode_ico_png_entry(rgba_256, 256)),
    ]
    write_file("icon.ico", encode_ico(ico_entries))

    # Sanity checks on magic bytes and non-zero payloads.
    for name, magic in (
        ("icon.png", b"\x89PNG\r\n\x1a\n"),
        ("128x128@2x.png", b"\x89PNG\r\n\x1a\n"),
        ("128x128.png", b"\x89PNG\r\n\x1a\n"),
        ("32x32.png", b"\x89PNG\r\n\x1a\n"),
        ("icon.ico", b"\x00\x00\x01\x00"),
    ):
        with open(os.path.join(ICON_DIR, name), "rb") as handle:
            head = handle.read(len(magic))
        assert head == magic, f"{name} has invalid magic header"
    assert len(tray_bytes) == 32 * 32 * 4
    print("icon generation complete")


if __name__ == "__main__":
    main()
