import argparse
from pathlib import Path
import re


def expected(source):
    for job, name, measurements in (
        ("linux", "Measure runner resources and free space for Linux test binaries", ["free -h", "nproc"]),
        ("linux-tests", "Free space for the Linux test archive and its extracted binaries", []),
    ):
        pattern = rf"^  {job}:\n(?:    [^\n]*\n)*?    steps:\n".encode()
        positions = list(re.finditer(pattern, source, re.MULTILINE))
        if len(positions) != 1:
            raise ValueError(f"expected one steps list in {job}")
        commands = ["df -h /", *measurements, "sudo rm -rf /usr/local/lib/android/sdk /usr/share/dotnet /opt/ghc", "df -h /"]
        block = [f"      - name: {name}", "        if: runner.environment == 'github-hosted'", "        run: |"]
        block.extend("          " + command for command in commands)
        start = positions[0].end()
        source = source[:start] + ("\n".join(block) + "\n").encode() + source[start:]
    return source


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Compare scratch check.yml with the two approved additions.")
    parser.add_argument("source", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    if args.candidate.read_bytes() != expected(args.source.read_bytes()):
        parser.exit(1, "scratch check.yml must differ by exactly the two approved hosted cleanup steps\n")
