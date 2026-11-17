# Records the size of each program in the comparison as raw rows in out/exe-sizes.jsonl:
# the file, its bytes and when it was built, so the site can show sizes from data instead
# of docs. Sizes are exact (no noise); a rebuild changes them, so every row keeps its date.
#
#   python -I scripts/exe_sizes.py          (from the repository root)
import json, os, datetime, subprocess

PROGRAMS = [
    # (name, path, what it is, same_screen): same_screen is true only for programs that show
    # the same order form, so sizes compare like for like. None of the other toolkits' rows
    # do: Slint's is InvoiceApp's whole app, GPUI's a prototype; compare them as "an app".
    ("hyperpane", "target/release/examples/hyperpane-bench.exe", "Hyperpane's order form benchmark, default features (access, gpu)", True),
    ("hyperpane-factura", "../invoiceapp/target/release/hyperpane-factura.exe", "Hyperpane's order form as built in InvoiceApp's tree for the first comparison (before access and gpu)", True),
    ("floor", "../invoiceapp/target/release/floor-probe.exe", "a bare Win32 window that paints two pixels (the floor; no UI toolkit)", False),
    ("slint", "../invoiceapp/target/release/invoiceapp-slint.exe", "InvoiceApp's whole Slint 1.18 app (many screens, PDF, its own deps), not the order form alone", False),
    ("gpui", "../invoiceapp-gpui/target/release/invoiceapp-gpui.exe", "InvoiceApp's GPUI prototype (a few screens), not the order form alone", False),
]

commit = subprocess.run(["git", "rev-parse", "--short", "HEAD"], capture_output=True, text=True).stdout.strip()
now = datetime.datetime.now().isoformat(timespec="seconds")
rows = []
for name, path, what, same in PROGRAMS:
    if not os.path.exists(path):
        print("missing:", path)
        continue
    st = os.stat(path)
    rows.append({
        "app": name,
        "file": os.path.basename(path),
        "bytes": st.st_size,
        "mb": round(st.st_size / 1048576, 2),
        "built": datetime.datetime.fromtimestamp(st.st_mtime).isoformat(timespec="seconds"),
        "what": what,
        "same_screen": same,
        "measured": now,
        "hyperpane_commit": commit,
    })
with open(os.path.join("out", "exe-sizes.jsonl"), "a", encoding="utf-8") as f:
    for r in rows:
        f.write(json.dumps(r, ensure_ascii=False) + "\n")
for r in rows:
    print(f"{r['app']:10} {r['mb']:7} MB  {r['file']}  built {r['built']}")
