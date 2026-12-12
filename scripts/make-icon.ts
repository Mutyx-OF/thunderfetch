/**
 * Generate the Turbofetch app icon with no image dependencies.
 *
 * Renders a rounded dark tile with a cyan→emerald bolt, then writes PNG sizes,
 * an .icns iconset and a PNG-compressed .ico. Run with `bun scripts/make-icon.ts`.
 */

import { deflateSync } from "node:zlib";
import { mkdirSync, writeFileSync, rmSync } from "node:fs";
import { execFileSync } from "node:child_process";

const SIZE = 1024;
const OUT = "src-tauri/icons";

type Point = [number, number];

const bolt: Point[] = [
  [0.585, 0.105],
  [0.285, 0.565],
  [0.455, 0.565],
  [0.395, 0.895],
  [0.715, 0.425],
  [0.535, 0.425],
];

function insidePolygon(x: number, y: number, points: Point[]): boolean {
  let inside = false;
  for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
    const [xi, yi] = points[i];
    const [xj, yj] = points[j];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) {
      inside = !inside;
    }
  }
  return inside;
}

function roundedCoverage(x: number, y: number): number {
  const r = SIZE * 0.225;
  const cx = Math.min(Math.max(x, r), SIZE - r);
  const cy = Math.min(Math.max(y, r), SIZE - r);
  const dx = x - cx;
  const dy = y - cy;
  const distance = Math.hypot(dx, dy);
  return Math.min(1, Math.max(0, r - distance + 0.5));
}

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) {
      crc = crc & 1 ? (crc >>> 1) ^ 0xedb88320 : crc >>> 1;
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function chunk(type: string, data: Uint8Array): Buffer {
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length);
  const typeBytes = Buffer.from(type, "ascii");
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([typeBytes, data])));
  return Buffer.concat([length, typeBytes, Buffer.from(data), crc]);
}

function encodePng(width: number, height: number, rgba: Uint8Array): Buffer {
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  const stride = width * 4;
  const raw = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y += 1) {
    raw[y * (stride + 1)] = 0;
    Buffer.from(rgba.buffer, y * stride, stride).copy(raw, y * (stride + 1) + 1);
  }
  return Buffer.concat([
    signature,
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw, { level: 9 })),
    chunk("IEND", new Uint8Array()),
  ]);
}

function render(): Uint8Array {
  const rgba = new Uint8Array(SIZE * SIZE * 4);
  const samples = 3;
  const glowCenter: Point = [0.5, 0.5];

  for (let y = 0; y < SIZE; y += 1) {
    for (let x = 0; x < SIZE; x += 1) {
      let tile = 0;
      let boltCover = 0;
      for (let sy = 0; sy < samples; sy += 1) {
        for (let sx = 0; sx < samples; sx += 1) {
          const px = x + (sx + 0.5) / samples;
          const py = y + (sy + 0.5) / samples;
          tile += roundedCoverage(px, py);
          const nx = px / SIZE;
          const ny = py / SIZE;
          if (insidePolygon(nx, ny, bolt)) boltCover += 1;
        }
      }
      const total = samples * samples;
      tile /= total;
      boltCover /= total;

      const ny = y / SIZE;
      const nx = x / SIZE;
      // Dark slate tile with a faint cyan corner light.
      const light = Math.max(0, 1 - Math.hypot(nx - 0.25, ny - 0.2) * 1.6);
      let r = 18 + light * 10;
      let g = 22 + light * 14;
      let b = 28 + light * 18;

      // Ambient glow behind the bolt.
      const glow = Math.max(0, 1 - Math.hypot(nx - glowCenter[0], ny - glowCenter[1]) * 2.4);
      r += glow * 6;
      g += glow * 34;
      b += glow * 38;

      if (boltCover > 0) {
        const mix = Math.min(1, Math.max(0, (ny - 0.1) / 0.8));
        const br = 34 + (16 - 34) * mix;
        const bg = 211 + (185 - 211) * mix;
        const bb = 238 + (129 - 238) * mix;
        r = r * (1 - boltCover) + br * boltCover;
        g = g * (1 - boltCover) + bg * boltCover;
        b = b * (1 - boltCover) + bb * boltCover;
      }

      // Inner hairline border.
      const edge = tile * (1 - Math.max(roundedCoverage(x - 2, y - 2), roundedCoverage(x + 2, y + 2)));
      r += edge * 60;
      g += edge * 62;
      b += edge * 66;

      const index = (y * SIZE + x) * 4;
      rgb(rgba, index, r, g, b, Math.round(tile * 255));
    }
  }
  return rgba;
}

function rgb(target: Uint8Array, index: number, r: number, g: number, b: number, a: number) {
  target[index] = Math.round(Math.min(255, Math.max(0, r)));
  target[index + 1] = Math.round(Math.min(255, Math.max(0, g)));
  target[index + 2] = Math.round(Math.min(255, Math.max(0, b)));
  target[index + 3] = Math.min(255, Math.max(0, a));
}

function icoFromPng(png: Buffer): Buffer {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(1, 4);
  const entry = Buffer.alloc(16);
  entry[0] = 0; // 256 px is encoded as 0
  entry[1] = 0;
  entry[2] = 0;
  entry[3] = 0;
  entry.writeUInt16LE(1, 4);
  entry.writeUInt16LE(32, 6);
  entry.writeUInt32LE(png.length, 8);
  entry.writeUInt32LE(22, 12);
  return Buffer.concat([header, entry, png]);
}

mkdirSync(OUT, { recursive: true });
mkdirSync(`${OUT}/icon.iconset`, { recursive: true });

const master = encodePng(SIZE, SIZE, render());
writeFileSync(`${OUT}/source-1024.png`, master);

const sizes: Array<[number, string]> = [
  [32, "32x32.png"],
  [128, "128x128.png"],
  [256, "128x128@2x.png"],
  [512, "icon-512.png"],
];

for (const [size, name] of sizes) {
  execFileSync("sips", ["-z", String(size), String(size), `${OUT}/source-1024.png`, "--out", `${OUT}/${name}`], {
    stdio: "ignore",
  });
}

for (const size of [16, 32, 128, 256, 512]) {
  execFileSync(
    "sips",
    [
      "-z",
      String(size),
      String(size),
      `${OUT}/source-1024.png`,
      "--out",
      `${OUT}/icon.iconset/icon_${size}x${size}.png`,
    ],
    { stdio: "ignore" },
  );
  execFileSync(
    "sips",
    [
      "-z",
      String(size * 2),
      String(size * 2),
      `${OUT}/source-1024.png`,
      "--out",
      `${OUT}/icon.iconset/icon_${size}x${size}@2x.png`,
    ],
    { stdio: "ignore" },
  );
}

execFileSync("iconutil", ["-c", "icns", `${OUT}/icon.iconset`, "-o", `${OUT}/icon.icns`], {
  stdio: "ignore",
});

execFileSync("sips", ["-z", "256", "256", `${OUT}/source-1024.png`, "--out", `${OUT}/icon-256.png`], {
  stdio: "ignore",
});
writeFileSync(`${OUT}/icon.ico`, icoFromPng(Buffer.from(await Bun.file(`${OUT}/icon-256.png`).arrayBuffer())));

rmSync(`${OUT}/icon.iconset`, { recursive: true, force: true });
rmSync(`${OUT}/source-1024.png`);
rmSync(`${OUT}/icon-256.png`);
console.log("icons written to", OUT);
