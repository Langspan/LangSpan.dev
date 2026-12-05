from pathlib import Path
import sys


FN_PREFIXES = ("fn ", "pub fn ", "pub(crate) fn ", "pub(super) fn ")
UNICODE_WHITE_SPACE = (
    " \t\n\v\f\r\x85\xa0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006"
    "\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000"
)


def check_model(model):
    markdown = (model / "README.md").read_bytes().decode("utf-8")
    references = [span.split(".rs::", 1) for span in markdown.split("`")[1::2]
                  if ".rs::" in span]
    if not references:
        raise ValueError(f"{model} must name its Rust transitions")
    for module, function in references:
        path = Path(f"{module}.rs")
        source = path.read_bytes().decode("utf-8")
        signatures = tuple(prefix + function + "(" for prefix in FN_PREFIXES)
        if not any(line.lstrip(UNICODE_WHITE_SPACE).startswith(signatures)
                   for line in source.split("\n")):
            raise ValueError(f"review {model}: {path} no longer declares {function}")


if __name__ == "__main__":
    try:
        models = sorted(p for p in Path("docs/evidence/models").iterdir() if p.is_dir())
        if not models:
            raise ValueError("no model directories in docs/evidence/models")
        for model in models:
            check_model(model)
    except (OSError, ValueError) as error:
        sys.exit(f"model-refs: {error}")
