"""Downloads the RAW test samples listed in reference/raw/samples.tsv and checks their SHA-256.

The samples come from https://raw.pixls.us and are CC0 (public domain). They are not in git
(about 200 MB); RAW tests skip the ones that are missing.

    python tools/fetch-raw-samples.py
"""

import hashlib
import pathlib
import sys
import urllib.parse
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent / "reference" / "raw"


def sha256(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    failed = 0
    for line in (ROOT / "samples.tsv").read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        name, digest, camera, url = line.split("\t")
        target = ROOT / name
        if target.exists() and sha256(target) == digest:
            print(f"ok       {name}")
            continue
        parts = urllib.parse.urlsplit(url)
        quoted = parts._replace(path=urllib.parse.quote(parts.path)).geturl()
        print(f"fetching {name}  ({camera})")
        tmp = target.with_suffix(target.suffix + ".part")
        with urllib.request.urlopen(quoted, timeout=120) as response, tmp.open("wb") as f:
            while chunk := response.read(1 << 20):
                f.write(chunk)
        if sha256(tmp) != digest:
            print(f"!! checksum mismatch for {name}; discarded")
            tmp.unlink()
            failed += 1
            continue
        tmp.replace(target)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
