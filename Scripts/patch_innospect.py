#!/usr/bin/env python3
"""Patch innospect 0.3.0 to tolerate a truncated optional Inno DLL tail.

The setup file table and all preceding metadata have already been parsed
before this optional decryption-DLL resource is read. In affected installers,
the resource length can exceed the remaining setup stream. In that case we
discard only the remaining optional tail; we do not alter file records,
callbacks, or any offsets already parsed. All earlier parser bounds checks
remain active.
"""
from pathlib import Path

roots = Path.home() / ".cargo" / "registry" / "src"
candidates = list(roots.glob("*/innospect-0.3.0/src/installer/setupfiles.rs"))
if len(candidates) != 1:
    raise SystemExit(
        f"Expected exactly one innospect 0.3.0 source file; found {len(candidates)}"
    )

path = candidates[0]
source = path.read_text()
old = '''    if version.at_least(4, 2, 2)
        && !version.at_least(6, 4, 0)
        && header.has_option(HeaderOption::EncryptionUsed)
    {
        files.decryption_dll = Some(blob(reader, "decryption DLL")?);
    }
'''
new = '''    if version.at_least(4, 2, 2)
        && !version.at_least(6, 4, 0)
        && header.has_option(HeaderOption::EncryptionUsed)
    {
        // The decryption DLL is an optional setup-time resource and is the
        // final field in this version range. Some installers have a length
        // that extends beyond the remaining setup stream. Preserve the
        // already-parsed file table and preceding metadata; consume the
        // optional tail only when its declared length is impossible.
        let mut candidate = reader.clone();
        let declared = candidate.u32_le("decryption DLL")?;
        let remaining = candidate.remaining();
        let length = usize::try_from(declared)
            .map_err(|_| Error::Overflow { what: "decryption DLL" })?;
        if length <= remaining {
            let start = candidate.pos();
            candidate.skip(length, "decryption DLL")?;
            files.decryption_dll = Some(start..candidate.pos());
        } else {
            candidate.skip(remaining, "decryption DLL")?;
        }
        *reader = candidate;
    }
'''
if source.count(old) != 1:
    raise SystemExit("innospect setupfiles.rs did not match the expected 0.3.0 source; refusing to patch")
path.write_text(source.replace(old, new))
print(f"Patched optional decryption-DLL handling in {path}")
