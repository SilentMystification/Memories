// Writes data/map.bin: coasts, borders, countries and cities for the map without a network.
//
//     node make_map.mjs WORLD_ATLAS EARCUT CITIES OUT
//
// WORLD_ATLAS  folder `package` of world-atlas 2.0.2 (npm): Natural Earth, public domain
// EARCUT       folder `package` of earcut 3.3.0 (npm), cuts areas into triangles
// CITIES       cities as lines of JSON: [name, latitude, longitude, population, capital],
//              made by cities.cjs from all-the-cities (npm): GeoNames, CC BY 4.0
//
// The form of the file is described in src/map.rs, which reads it.

import fs from 'fs';
import path from 'path';
import { pathToFileURL } from 'url';

const [atlas, earcutFolder, citiesFile, out] = process.argv.slice(2);
const earcut = (await import(pathToFileURL(path.join(earcutFolder, 'src/earcut.js')))).default;

const SIDE = 2 ** 18; // Of the world in the projection of Mercator.
const SMALLEST_CITY = 30000;

const bytes = [];
const u32 = (n) => bytes.push(n & 255, (n >>> 8) & 255, (n >>> 16) & 255, (n >>> 24) & 255);
const varint = (n, to = bytes) => {
  while (n > 127) {
    to.push((n & 127) | 128);
    n = Math.floor(n / 128);
  }
  to.push(n);
};
const signed = (n, to) => varint(n < 0 ? -2 * n - 1 : 2 * n, to);
const text = (s) => {
  const utf8 = Buffer.from(s, 'utf8').subarray(0, 255);
  bytes.push(utf8.length, ...utf8);
};

const project = ([longitude, latitude]) => {
  const x = (longitude + 180) / 360;
  const sin = Math.sin((latitude * Math.PI) / 180);
  const y = 0.5 - Math.log((1 + sin) / (1 - sin)) / (4 * Math.PI);
  return [x, y].map((v) => Math.round(Math.min(Math.max(v || 0, 0), 1) * SIDE));
};

function level(file) {
  const world = JSON.parse(fs.readFileSync(path.join(atlas, file)));
  const { scale, translate } = world.transform;
  const uses = new Map();
  const walk = (arcs, f) => (Array.isArray(arcs) ? arcs.forEach((a) => walk(a, f)) : f(arcs));
  for (const country of world.objects.countries.geometries) {
    walk(country.arcs ?? [], (a) => {
      const i = a < 0 ? ~a : a;
      uses.set(i, (uses.get(i) ?? 0) + 1);
    });
  }
  // All arcs one after the other. Points that are equal now are left out.
  const points = [];
  const arcs = world.arcs.map((arc, i) => {
    let [x, y] = [0, 0];
    const first = points.length;
    for (const [dx, dy] of arc) {
      x += dx;
      y += dy;
      const at = project([x * scale[0] + translate[0], y * scale[1] + translate[1]]);
      const last = points[points.length - 1];
      if (points.length === first || last[0] !== at[0] || last[1] !== at[1]) points.push(at);
    }
    return { first, count: points.length - first, border: (uses.get(i) ?? 0) > 1 };
  });
  const ring = (list) => {
    const indices = [];
    for (const a of list) {
      const arc = arcs[a < 0 ? ~a : a];
      let part = Array.from({ length: arc.count }, (_, i) => arc.first + i);
      if (a < 0) part.reverse();
      // The end of one arc is the start of the next.
      indices.push(...part.slice(0, -1));
    }
    return indices;
  };
  const areas = [];
  // Cuts a ring at one side of a line, by the way of Sutherland and Hodgman.
  const clip = (ring, inside) =>
    ring.flatMap((b, i) => {
      const a = ring[(i + ring.length - 1) % ring.length];
      const out = [];
      if (inside(a[0] - SIDE) !== inside(b[0] - SIDE)) {
        const t = (SIDE - a[0]) / (b[0] - a[0]);
        out.push([SIDE, Math.round(a[1] + (b[1] - a[1]) * t)]);
      }
      if (inside(b[0] - SIDE)) out.push(b);
      return out;
    });
  for (const land of world.objects.land.geometries) {
    for (const polygon of land.arcs) {
      const rings = polygon.map(ring).filter((r) => r.length > 2);
      if (!rings.length) continue;
      const crosses = (r) =>
        r.some((i, n) => Math.abs(points[i][0] - points[r[(n + 1) % r.length]][0]) > SIDE / 2);
      const south = (r) => r.some((i) => points[i][1] >= SIDE);
      if (crosses(rings[0]) && !south(rings[0])) {
        // Land on both sides of the date line, such as in Siberia. Its two parts get points of
        // their own, each as a line of only one point, so nothing more is drawn along them.
        const unwrapped = rings.map((r) => {
          let by = 0;
          let last = points[r[0]][0];
          return r.map((i) => {
            const [x, y] = points[i];
            if (Math.abs(x - last) > SIDE / 2) by += x < last ? SIDE : -SIDE;
            last = x;
            return [x + by, y];
          });
        });
        const least = (r) => r.reduce((m, [x]) => Math.min(m, x), Infinity);
        const shift = least(unwrapped[0]) < 0 ? SIDE : 0;
        const west = least(unwrapped[0]) + shift;
        for (const r of unwrapped) {
          const by = least(r) + shift < west ? shift + SIDE : shift;
          r.forEach((p) => (p[0] += r === unwrapped[0] ? shift : by));
        }
        for (const [inside, by] of [[(d) => d <= 0, 0], [(d) => d > 0, SIDE]]) {
          const parts = unwrapped
            .map((r) => clip(r, inside).map(([x, y]) => [x - by, y]))
            .filter((r) => r.length > 2);
          if (!parts.length) continue;
          const first = points.length;
          const part = parts.flat();
          points.push(...part);
          part.forEach((_, i) => arcs.push({ first: first + i, count: 1, border: false }));
          const holes = [];
          let sum = 0;
          for (const r of parts.slice(0, -1)) holes.push((sum += r.length));
          areas.push(earcut(part.flat(), holes).map((i) => first + i));
        }
        continue;
      }
      const all = rings.flat();
      const holes = [];
      let sum = 0;
      for (const r of rings.slice(0, -1)) holes.push((sum += r.length));
      const flat = all.flatMap((i) => points[i]);
      const cut = earcut(flat, holes).map((i) => all[i]);
      if (cut.length) areas.push(cut);
    }
  }
  const packed = { points: [], arcs: [], areas: [] };
  let last = [0, 0];
  for (const at of points) {
    signed(at[0] - last[0], packed.points);
    signed(at[1] - last[1], packed.points);
    last = at;
  }
  for (const arc of arcs) varint(arc.count * 2 + (arc.border ? 1 : 0), packed.arcs);
  for (const area of areas) {
    varint(area.length / 3, packed.areas);
    // Each triangle begins with its smallest corner, and they are in that order, which
    // makes the numbers small.
    const triangles = [];
    for (let i = 0; i < area.length; i += 3) {
      const t = area.slice(i, i + 3);
      while (t[0] !== Math.min(...t)) t.push(t.shift());
      triangles.push(t);
    }
    triangles.sort((a, b) => a[0] - b[0]);
    let before = 0;
    for (const [a, b, c] of triangles) {
      signed(a - before, packed.areas);
      varint(b - a, packed.areas);
      varint(c - a, packed.areas);
      before = a;
    }
  }
  u32(points.length);
  u32(arcs.length);
  u32(areas.length);
  u32(areas.reduce((n, a) => n + a.length, 0));
  for (const part of [packed.points, packed.arcs, packed.areas]) {
    u32(part.length);
    for (const b of part) bytes.push(b);
  }
  console.log(file, points.length, 'points', areas.length, 'areas', bytes.length, 'bytes so far');
  return world;
}

bytes.push(...Buffer.from('map1\0\0\0\0', 'latin1'));
level('countries-50m.json');
const world = level('countries-10m.json');

// Countries with the middle of their largest part, the largest first.
const { scale, translate } = world.transform;
const decoded = world.arcs.map((arc) => {
  let [x, y] = [0, 0];
  return arc.map(([dx, dy]) => {
    x += dx;
    y += dy;
    return project([x * scale[0] + translate[0], y * scale[1] + translate[1]]);
  });
});
const countries = [];
for (const country of world.objects.countries.geometries) {
  const polygons = country.type === 'Polygon' ? [country.arcs] : country.arcs ?? [];
  let best = null;
  for (const [outer] of polygons) {
    const ring = outer.flatMap((a) => (a < 0 ? [...decoded[~a]].reverse() : decoded[a]));
    let [area, x, y] = [0, 0, 0];
    for (let i = 0; i < ring.length; i++) {
      const [a, b] = [ring[i], ring[(i + 1) % ring.length]];
      const cross = a[0] * b[1] - b[0] * a[1];
      area += cross / 2;
      x += ((a[0] + b[0]) * cross) / 6;
      y += ((a[1] + b[1]) * cross) / 6;
    }
    if (area && (!best || Math.abs(area) > best.area)) {
      best = { area: Math.abs(area), at: [x / area, y / area].map(Math.round) };
    }
  }
  if (best) countries.push({ name: country.properties.name, ...best });
}
countries.sort((a, b) => b.area - a.area);
u32(countries.length);
for (const { name, area, at } of countries) {
  u32(at[0]);
  u32(at[1]);
  // About how wide it is.
  u32(Math.round(Math.sqrt(area)));
  text(name);
}

const cities = fs
  .readFileSync(citiesFile, 'utf8')
  .split('\n')
  .filter(Boolean)
  .map((line) => JSON.parse(line))
  .filter(([, , , people, capital]) => people >= SMALLEST_CITY || capital);
cities.sort((a, b) => b[3] - a[3] || (a[0] < b[0] ? -1 : 1));
u32(cities.length);
for (const [name, latitude, longitude, people, capital] of cities) {
  const at = project([longitude, latitude]);
  u32(at[0]);
  u32(at[1]);
  u32(people * 2 + (capital ? 1 : 0));
  text(name);
}
fs.writeFileSync(out, Buffer.from(bytes));
console.log(countries.length, 'countries', cities.length, 'cities', bytes.length, 'bytes');
