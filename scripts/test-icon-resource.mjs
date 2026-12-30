// Check that the built Windows executables carry Alice's icon as a real
// resource (RT_ICON + RT_GROUP_ICON), not only as the loose runtime/alice.ico.
//
// Explorer, the Start menu, Task Manager, Alt+Tab and the uninstaller read
// the icon from the executable's resources. Run with Bun or Node after
// `cargo build --release --workspace`. Skips when the Windows binaries are
// not present (for example on Linux or macOS).
import { readFileSync, existsSync } from 'node:fs';

let checks = 0;
let failed = 0;
function ok(condition, label) {
  checks++;
  if (condition) {
    console.log(`  ok ${checks} - ${label}`);
  } else {
    failed++;
    console.log(`  FAIL ${checks} - ${label}`);
  }
}

function readIco(path) {
  const ico = readFileSync(path);
  ok(ico.length >= 6 && ico.readUInt16LE(0) === 0 && ico.readUInt16LE(2) === 1, `${path} is an ICO file`);
  const count = ico.readUInt16LE(4);
  const frames = [];
  for (let i = 0; i < count; i++) {
    const at = 6 + i * 16;
    frames.push({
      width: ico[at] || 256,
      height: ico[at + 1] || 256,
      size: ico.readUInt32LE(at + 8),
      offset: ico.readUInt32LE(at + 12),
    });
  }
  return { ico, frames };
}

function readResources(path) {
  const d = readFileSync(path);
  ok(d.readUInt16LE(0) === 0x5a4d, `${path} has an MZ header`);
  const pe = d.readUInt32LE(0x3c);
  ok(d.toString('latin1', pe, pe + 4) === 'PE\0\0', `${path} has a PE header`);
  const machine = d.readUInt16LE(pe + 4);
  const sections = d.readUInt16LE(pe + 6);
  const optSize = d.readUInt16LE(pe + 20);
  const opt = pe + 24;
  const magic = d.readUInt16LE(opt);
  const dirs = opt + (magic === 0x20b ? 112 : 96);
  const rsrcRva = d.readUInt32LE(dirs + 2 * 8);
  const rsrcSize = d.readUInt32LE(dirs + 2 * 8 + 4);
  ok(machine === 0x8664, `${path} is x86_64`);
  ok(rsrcRva !== 0 && rsrcSize > 0, `${path} has a resource directory`);
  if (!rsrcRva) return { d, machine, resources: new Map() };
  let base = 0;
  for (let i = 0; i < sections; i++) {
    const s = opt + optSize + i * 40;
    const va = d.readUInt32LE(s + 12);
    const rawSize = d.readUInt32LE(s + 16);
    const raw = d.readUInt32LE(s + 20);
    if (rsrcRva >= va && rsrcRva < va + Math.max(rawSize, 1)) {
      base = raw + (rsrcRva - va);
      break;
    }
  }
  ok(base > 0, `${path} resource directory maps to a section`);
  // Only the three levels used here: type -> name ID -> language -> data.
  const resources = new Map();
  const root = base;
  const types = d.readUInt16LE(root + 12);
  const rootIds = d.readUInt16LE(root + 14);
  for (let t = 0; t < types + rootIds; t++) {
    const typeEntry = root + 16 + t * 8;
    const type = d.readUInt32LE(typeEntry);
    const typeOff = d.readUInt32LE(typeEntry + 4);
    ok((typeOff & 0x80000000) !== 0, `${path} resource type ${type} is a directory`);
    const typeDir = base + (typeOff & 0x7fffffff);
    const names = d.readUInt16LE(typeDir + 14);
    const map = new Map();
    for (let n = 0; n < names; n++) {
      const nameEntry = typeDir + 16 + n * 8;
      const id = d.readUInt32LE(nameEntry);
      const nameOff = d.readUInt32LE(nameEntry + 4);
      const nameDir = base + (nameOff & 0x7fffffff);
      const langs = d.readUInt16LE(nameDir + 14);
      const langEntry = nameDir + 16;
      const langId = d.readUInt32LE(langEntry);
      const dataOff = d.readUInt32LE(langEntry + 4);
      const dataEntry = base + dataOff;
      const rva = d.readUInt32LE(dataEntry);
      const size = d.readUInt32LE(dataEntry + 4);
      // Map the RVA back to a file offset through the section table.
      let off = 0;
      for (let i = 0; i < sections; i++) {
        const s = opt + optSize + i * 40;
        const va = d.readUInt32LE(s + 12);
        const rawSize = d.readUInt32LE(s + 16);
        const raw = d.readUInt32LE(s + 20);
        if (rva >= va && rva < va + rawSize) {
          off = raw + (rva - va);
          break;
        }
      }
      ok(langs >= 1 && off > 0 && off + size <= d.length, `${path} type ${type} id ${id} data is valid`);
      ok(langId === 0x0409, `${path} type ${type} id ${id} language is en-US (0x0409)`);
      map.set(id, { rva, size, off });
    }
    resources.set(type, map);
  }
  return { d, machine, resources };
}

const icoPath = 'runtime/alice.ico';
const exePaths = ['target/release/alice-app.exe', 'target/release/alice.exe'];
const present = exePaths.filter((exe) => existsSync(exe));
if (present.length === 0) {
  console.log('skipped: Windows release binaries are not built');
  process.exit(0);
}
// A partial build is a failure, not a skip: both Windows executables carry the icon.
for (const exe of exePaths) {
  if (!existsSync(exe)) {
    console.log(`FAIL missing ${exe} (the other Windows release binary exists)`);
    process.exit(1);
  }
}
const { ico, frames } = readIco(icoPath);
ok(frames.length === 9, `${icoPath} has 9 frames`);

for (const exe of exePaths) {
  console.log(exe);
  const { d, resources } = readResources(exe);
  const icons = resources.get(3);
  const groups = resources.get(14);
  ok(icons && icons.size === frames.length, `${exe} has ${frames.length} RT_ICON entries`);
  ok(groups && groups.size === 1 && groups.has(1), `${exe} has RT_GROUP_ICON id 1`);
  if (!icons || !groups || !groups.has(1)) continue;
  const group = groups.get(1);
  const g = d.subarray(group.off, group.off + group.size);
  ok(g.readUInt16LE(0) === 0 && g.readUInt16LE(2) === 1, `${exe} group icon header`);
  const count = g.readUInt16LE(4);
  ok(count === frames.length, `${exe} group icon lists ${frames.length} frames`);
  let allMatch = true;
  for (let i = 0; i < count; i++) {
    const at = 6 + i * 14;
    const width = g[at] || 256;
    const height = g[at + 1] || 256;
    const size = g.readUInt32LE(at + 8);
    const id = g.readUInt16LE(at + 12);
    const icon = icons.get(id);
    const frame = frames[i];
    const bytesMatch =
      icon &&
      icon.size === size &&
      size === frame.size &&
      icon.off > 0 &&
      d.subarray(icon.off, icon.off + size).equals(ico.subarray(frame.offset, frame.offset + size));
    if (!(width === frame.width && height === frame.height && bytesMatch)) {
      allMatch = false;
      console.log(`    frame ${i + 1} mismatch: ${width}x${height} id ${id}`);
    }
  }
  ok(allMatch, `${exe} group icon frames match runtime/alice.ico byte for byte`);
}

console.log(failed ? `\n${failed} of ${checks} checks FAILED` : `\nALL ${checks} CHECKS PASS`);
process.exit(failed ? 1 : 0);
