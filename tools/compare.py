"""Run by hand on Linux. See docs/decisions/pdf-comparison.md."""
from pathlib import Path
import sys
import time
import subprocess
import tempfile


def pdfium(path):
    import pypdfium2 as pdf
    start = time.perf_counter_ns()
    doc = pdf.PdfDocument(path)
    doc.init_forms()
    elapsed = time.perf_counter_ns() - start
    for i, page in enumerate(doc):
        start = time.perf_counter_ns()
        bitmap = page.render(scale=1, draw_annots=True, may_draw_forms=True)
        elapsed += time.perf_counter_ns() - start
        bitmap.to_pil().save(f"pdfium-{i}.ppm")
    print(elapsed // 1000)


def invented(folder):
    from reportlab.pdfgen.canvas import Canvas
    from PIL import Image, ImageDraw
    from reportlab.lib.utils import ImageReader
    scan = Image.new("RGB", (240, 120), "white")
    ImageDraw.Draw(scan).text((12, 24), "Scan 42", fill="black", font_size=32)
    for name in ["form", "scan", "alpha", "note", "text", "locked"]:
        c = Canvas(str(folder / (name+".pdf")), pagesize=(240,120),
                   invariant=1, encrypt="test" if name == "locked" else None)
        if name == "form":
            c.acroForm.textfield(name="field", value="Uturis 42", x=20, y=45,
                                 width=180, height=35, fontSize=20)
        elif name == "note":
            c.textAnnotation("Note", Rect=(50,40,85,75))
        elif name == "scan":
            c.drawImage(ImageReader(scan), 0, 0)
        elif name == "alpha":
            for x, color in [(20,"navy"), (90,"orange")]:
                c.setFillColor(color)
                c.setFillAlpha(.6)
                c.rect(x,15,115,90,fill=1)
        else:
            c.setFont("Times-Roman", 24)
            c.drawString(10,48,"April 42 fi W")
        c.showPage()
        c.save()
    (folder/"cut.pdf").write_bytes((folder/"text.pdf").read_bytes()[:-80])


def run(cmd, cwd):
    proc = subprocess.Popen(cmd, cwd=cwd, stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, text=True)
    peak = 0
    while proc.poll() is None:
        try:
            status = Path(f"/proc/{proc.pid}/status").read_text()
            for line in status.splitlines():
                if line.startswith("VmHWM:"):
                    peak = max(peak, int(line.split()[1]))
        except (FileNotFoundError, ProcessLookupError):
            pass
        time.sleep(.0005)
    if proc.returncode:
        return "error"
    return f"{int(proc.stdout.read()) / 1000:.2f} / {peak / 1024:.1f}"


def compare(binary, folder):
    from PIL import Image, ImageChops
    with tempfile.TemporaryDirectory() as tmp:
        invented(Path(tmp))
        for path in sorted([*folder.glob("*.pdf"), *Path(tmp).glob("*.pdf")]):
            with tempfile.TemporaryDirectory() as out:
                a = run([binary, path], out)
                b = run([sys.executable, Path(__file__).resolve(), "--pdfium", path], out)
                counts = []
                for i, f in enumerate(sorted(Path(out).glob("hayro-*.ppm"))):
                    other = Path(out)/f.name.replace("hayro","pdfium")
                    if not other.exists():
                        break
                    left, right = Image.open(f), Image.open(other)
                    # A fractional page box can add a white border pixel.
                    size = tuple(map(max, left.size, right.size))
                    pair = Image.new("RGB", (2*size[0], size[1]), "white")
                    pair.paste(left)
                    pair.paste(right, (size[0],0))
                    diff = ImageChops.difference(pair.crop((0,0,*size)),
                          pair.crop((size[0],0,2*size[0],size[1])))
                    r,g,blue = diff.split()
                    counts.append(sum(ImageChops.lighter(ImageChops.lighter(r,g),blue).histogram()[33:]))
                    pair.save(folder/f"{path.stem}-{i}.png")
                assert len(counts) == len(list(Path(out).glob("pdfium-*.ppm"))) or "error" in (a,b)
                print(f"| {path.stem} | {a} | {b} | {counts or '—'} |", flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "--pdfium":
        pdfium(sys.argv[2])
    else:
        compare(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
