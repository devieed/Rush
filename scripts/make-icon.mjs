import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

function crc32(buf) {
  let c = ~0;
  for (let i = 0; i < buf.length; i += 1) {
    c ^= buf[i];
    for (let k = 0; k < 8; k += 1) {
      c = c & 1 ? (0xedb88320 ^ (c >>> 1)) : c >>> 1;
    }
  }
  return ~c >>> 0;
}

function chunk(type, data) {
  const typeBuf = Buffer.from(type);
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])));
  return Buffer.concat([len, typeBuf, data, crc]);
}

function png(size, rgba) {
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  const row = Buffer.alloc((size * 4 + 1) * size);
  for (let y = 0; y < size; y += 1) {
    const rowStart = y * (size * 4 + 1);
    row[rowStart] = 0;
    for (let x = 0; x < size; x += 1) {
      const i = rowStart + 1 + x * 4;
      const cx = x - size / 2;
      const cy = y - size / 2;
      const inside = cx * cx + cy * cy <= (size * 0.38) ** 2;
      if (inside) {
        row[i] = rgba[0];
        row[i + 1] = rgba[1];
        row[i + 2] = rgba[2];
        row[i + 3] = 255;
      } else {
        row[i + 3] = 0;
      }
    }
  }
  const idat = zlib.deflateSync(row);
  return Buffer.concat([signature, chunk("IHDR", ihdr), chunk("IDAT", idat), chunk("IEND", Buffer.alloc(0))]);
}

const out = path.resolve("app-icon.png");
fs.writeFileSync(out, png(512, [88, 148, 247]));
console.log("wrote", out);
