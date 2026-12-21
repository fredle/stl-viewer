// Writes the small FBX fixtures the tests read: a 1-unit cube moved 10 units
// along X with one red material, as ASCII and as binary (FBX 7.4, no
// compression), plus a scene with no geometry. Run: node make-fixtures.mjs
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
const dir = path.dirname(fileURLToPath(import.meta.url));

const verts = [0,0,0, 1,0,0, 1,1,0, 0,1,0, 0,0,1, 1,0,1, 1,1,1, 0,1,1];
// Quads, the last index of each polygon stored as ~index.
const quads = [[0,3,2,1],[4,5,6,7],[0,1,5,4],[1,2,6,5],[2,3,7,6],[3,0,4,7]];
const poly = quads.flatMap(q => q.map((v, i) => (i === q.length - 1 ? -v - 1 : v)));

// A tiny node tree: [name, props, children]; a prop is a number (int), a
// string, or { d: [...] } / { i: [...] } for double / int arrays, or { l: n } int64.
const tree = (withMesh) => {
  const objs = [];
  const conns = [];
  if (withMesh) {
    objs.push(['Geometry', [{ l: 1 }, 'Cube\x00\x01Geometry', 'Mesh'], [
      ['Vertices', [{ d: verts }], []],
      ['PolygonVertexIndex', [{ i: poly }], []],
      ['LayerElementMaterial', [0], [
        ['Version', [101], []],
        ['Name', [''], []],
        ['MappingInformationType', ['AllSame'], []],
        ['ReferenceInformationType', ['IndexToDirect'], []],
        ['Materials', [{ i: [0] }], []],
      ]],
      ['Layer', [0], [['Version', [100], []], ['LayerElement', [], [['Type', ['LayerElementMaterial'], []], ['TypedIndex', [0], []]]]]],
    ]]);
    objs.push(['Model', [{ l: 2 }, 'Cube\x00\x01Model', 'Mesh'], [
      ['Version', [232], []],
      ['Properties70', [], [['P', ['Lcl Translation', 'Lcl Translation', '', 'A', 10.0, 0.0, 0.0], []]]],
    ]]);
    objs.push(['Material', [{ l: 3 }, 'Red\x00\x01Material', ''], [
      ['Version', [102], []],
      ['ShadingModel', ['phong'], []],
      ['Properties70', [], [['P', ['DiffuseColor', 'Color', '', 'A', 1.0, 0.0, 0.0], []]]],
    ]]);
    conns.push(['C', ['OO', { l: 1 }, { l: 2 }], []], ['C', ['OO', { l: 2 }, { l: 0 }], []], ['C', ['OO', { l: 3 }, { l: 2 }], []]);
  }
  return [
    ['FBXHeaderExtension', [], [['FBXHeaderVersion', [1003], []], ['FBXVersion', [7400], []]]],
    ['Objects', [], objs],
    ['Connections', [], conns],
  ];
};

// ---- ASCII
const num = (n) => (Number.isInteger(n) ? String(n) : n.toString());
const asciiProp = (p) => {
  if (typeof p === 'number') return num(p);
  if (typeof p === 'string') return `"${p.replace('\x00\x01', '::')}"`;
  if (p.l !== undefined) return String(p.l);
  const a = p.d || p.i;
  return `*${a.length} {\n a: ${a.join(',')}\n}`;
};
const asciiNode = (n, depth) => {
  const [name, props, kids] = n;
  const pad = '\t'.repeat(depth);
  const arr = props.length === 1 && typeof props[0] === 'object' && (props[0].d || props[0].i);
  let s = `${pad}${name}: ${arr ? asciiProp(props[0]).replace(/\n/g, '\n' + pad) : props.map(asciiProp).join(', ')}`;
  if (kids.length) s += ` {\n${kids.map((k) => asciiNode(k, depth + 1)).join('\n')}\n${pad}}`;
  return s;
};
const ascii = (t) => `; FBX 7.4.0 project file\n${t.map((n) => asciiNode(n, 0)).join('\n')}\n`;

// ---- Binary
const u32 = (n) => { const b = Buffer.alloc(4); b.writeUInt32LE(n >>> 0); return b; };
const propBin = (p) => {
  if (typeof p === 'number') {
    if (Number.isInteger(p)) { const b = Buffer.alloc(5); b.write('I'); b.writeInt32LE(p, 1); return b; }
    const b = Buffer.alloc(9); b.write('D'); b.writeDoubleLE(p, 1); return b;
  }
  if (typeof p === 'string') { const s = Buffer.from(p, 'latin1'); return Buffer.concat([Buffer.from('S'), u32(s.length), s]); }
  if (p.l !== undefined) { const b = Buffer.alloc(9); b.write('L'); b.writeBigInt64LE(BigInt(p.l), 1); return b; }
  const isD = !!p.d; const a = p.d || p.i;
  const data = Buffer.alloc(a.length * (isD ? 8 : 4));
  a.forEach((v, i) => (isD ? data.writeDoubleLE(v, i * 8) : data.writeInt32LE(v, i * 4)));
  return Buffer.concat([Buffer.from(isD ? 'd' : 'i'), u32(a.length), u32(0), u32(data.length), data]);
};
// Strings that a real file writes as "Name\0\1Class" keep their separator.
const nodeBin = (n, offset) => {
  const [name, props, kids] = n;
  const pb = Buffer.concat(props.map(propBin));
  const nm = Buffer.from(name, 'latin1');
  const headLen = 13 + nm.length;
  let at = offset + headLen + pb.length;
  const kidBufs = [];
  for (const k of kids) { const b = nodeBin(k, at); kidBufs.push(b); at += b.length; }
  if (kids.length) { kidBufs.push(Buffer.alloc(13)); at += 13; }
  const head = Buffer.concat([u32(at), u32(props.length), u32(pb.length), Buffer.from([nm.length]), nm]);
  return Buffer.concat([head, pb, ...kidBufs]);
};
const binary = (t) => {
  const magic = Buffer.concat([Buffer.from('Kaydara FBX Binary  \x00\x1a\x00', 'latin1'), u32(7400)]);
  let at = magic.length; const parts = [magic];
  for (const n of t) { const b = nodeBin(n, at); parts.push(b); at += b.length; }
  parts.push(Buffer.alloc(13), Buffer.alloc(160));
  return Buffer.concat(parts);
};

fs.writeFileSync(path.join(dir, 'cube-ascii.fbx'), ascii(tree(true)));
fs.writeFileSync(path.join(dir, 'cube-binary.fbx'), binary(tree(true)));
fs.writeFileSync(path.join(dir, 'empty-scene.fbx'), binary(tree(false)));
