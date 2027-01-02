#!/usr/bin/env node
'use strict';

// Stamp the recolored controller icon and Windows version information into the
// Rust-built executable. windres needs a C preprocessor, which the lean
// windows-gnu toolchain here does not ship; resedit edits the finished PE
// directly instead and has no native dependencies.
const fs = require('node:fs');
const path = require('node:path');
const { NtExecutable, NtExecutableResource, Data, Resource } = require('resedit');

const [exeArg, icoArg] = process.argv.slice(2);
if (!exeArg) {
  console.error('usage: node tools/icon-embed.cjs <exe> [icon.ico]');
  process.exit(2);
}

const exePath = path.resolve(exeArg);
const icoPath = path.resolve(icoArg || path.join(__dirname, '..', 'assets', 'padmate.ico'));
const exe = NtExecutable.from(fs.readFileSync(exePath), { ignoreCert: true });
const res = NtExecutableResource.from(exe);

const ico = Data.IconFile.from(fs.readFileSync(icoPath));
const iconItems = ico.icons.map((item) => item.data);
Resource.IconGroupEntry.replaceIconsForResource(res.entries, 1, 0x409, iconItems);

const version = Resource.VersionInfo.create(
  0x409,
  {
    fileVersionMS: (1 << 16) | 0,
    fileVersionLS: 0,
    productVersionMS: (1 << 16) | 0,
    productVersionLS: 0,
    fileFlagsMask: 0x3f,
    fileFlags: 0,
    fileOS: 0x40004,
    fileType: 0x1,
    fileSubtype: 0,
    fileDateMS: 0,
    fileDateLS: 0,
  },
  [
    {
      lang: 0x409,
      codepage: 1200,
      values: {
        CompanyName: 'padmate lite contributors',
        FileDescription: 'padmate lite',
        FileVersion: '0.2.27',
        InternalName: 'padmate-lite',
        LegalCopyright: 'MIT License',
        OriginalFilename: 'padmate-lite.exe',
        ProductName: 'padmate lite',
        ProductVersion: '0.2.27',
      },
    },
  ],
);
version.outputToResourceEntries(res.entries);

res.outputResource(exe);
const output = Buffer.from(exe.generate());
fs.writeFileSync(exePath, output);
console.log(`icon + version info embedded: ${exePath} (${output.length} bytes)`);
