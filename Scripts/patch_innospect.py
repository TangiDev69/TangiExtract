#!/usr/bin/env python3
"""Apply a narrowly scoped compatibility patch to innospect 0.3.0.

Inno's EncryptionUsed flag can be present even when the optional ISCcrypt
payload is omitted. The file records have already been parsed at this point.
Accept only the precise case where the DLL length field exists but declares
more bytes than remain and zero payload bytes remain. Any partial payload,
missing length field, or other malformed metadata still fails closed.
"""
from pathlib import Path
import sys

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
        // ISCcrypt is an optional setup-time resource. Some otherwise
        // readable installers set EncryptionUsed but omit its payload.
        // Preserve strict bounds checks: tolerate only a length field whose
        // declared payload is absent in full; reject partial/truncated data.
        let mut candidate = reader.clone();
        let declared = candidate.u32_le("decryption DLL")?;
        let remaining = candidate.remaining();
        let length = usize::try_from(declared)
            .map_err(|_| Error::Overflow { what: "decryption DLL" })?;
        if length <= remaining {
            let start = candidate.pos();
            candidate.skip(length, "decryption DLL")?;
            files.decryption_dll = Some(start..candidate.pos());
            *reader = candidate;
        } else if remaining == 0 {
            // The four-byte optional blob length is present, but its payload
            // is not. No file-record bytes are skipped or reinterpreted.
            *reader = candidate;
        } else {
            return Err(Error::Truncated { what: "decryption DLL" });
        }
    }
'''
if source.count(old) != 1:
    raise SystemExit("innospect setupfiles.rs did not match the expected 0.3.0 source; refusing to patch")
path.write_text(source.replace(old, new))
print(f"Patched optional decryption-DLL handling in {path}")
