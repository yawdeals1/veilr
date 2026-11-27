"""Regenerates the personal-context fixtures in this folder (B4-05).

Standard library only:  python make_fixtures.py

- resume.pdf       one-page PDF with a text layer (Helvetica, WinAnsi)
- scanned.pdf      one-page PDF holding only an image, like a scan: no text layer
- resume.docx      minimal Word document: paragraphs, a tab, a line break, a table
- resume.txt       UTF-8 with a byte-order mark
- notes.md         Markdown reference document
- tiny.txt         under 100 characters of text

All content is made up.
"""

import zipfile
from pathlib import Path

HERE = Path(__file__).parent

RESUME_LINES = [
    "Alex Example - Senior Backend Engineer",
    "Experience: 2021 to now, Example Payments. Led the billing platform rewrite in Rust.",
    "Cut failed payments by 30 percent and moved 2 million accounts with no downtime.",
    "2017 to 2021, Sample Corp. Built the invoicing service in Go and PostgreSQL.",
    "Skills: Rust, Go, SQL, distributed systems, incident response.",
]


def pdf(objects):
    """Serialises numbered PDF objects with a correct cross-reference table."""
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += f"{i} 0 obj\n".encode() + body + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode()
    for off in offsets:
        out += f"{off:010d} 00000 n \n".encode()
    out += f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return bytes(out)


def stream(dictionary, data):
    return f"<< {dictionary} /Length {len(data)} >>\nstream\n".encode() + data + b"\nendstream"


def pdf_escape(s):
    return s.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def text_pdf():
    ops = ["BT", "/F1 11 Tf", "72 720 Td", "16 TL"]
    for line in RESUME_LINES:
        ops.append(f"({pdf_escape(line)}) Tj T*")
    ops.append("ET")
    content = "\n".join(ops).encode("latin-1")
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
        b"/Resources << /Font << /F1 5 0 R >> >> >>",
        stream("", content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    ])


def scanned_pdf():
    w = h = 16
    pixels = bytes((x * 16 + y * 8) % 256 for y in range(h) for x in range(w))
    content = b"q 468 0 0 600 72 96 cm /Im1 Do Q"
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
        b"/Resources << /XObject << /Im1 5 0 R >> >> >>",
        stream("", content),
        stream(
            f"/Type /XObject /Subtype /Image /Width {w} /Height {h} "
            "/ColorSpace /DeviceGray /BitsPerComponent 8",
            pixels,
        ),
    ])


def docx():
    w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"

    def para(text):
        return f'<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>'

    body = "".join([
        para("Alex Example"),
        '<w:p><w:r><w:t>Senior Backend Engineer</w:t><w:tab/><w:t>Rust &amp; Go</w:t>'
        "<w:br/><w:t>alex@example.com</w:t></w:r></w:p>",
        "<w:p/>",
        para(RESUME_LINES[1]),
        para(RESUME_LINES[2]),
        "<w:tbl><w:tr>"
        "<w:tc><w:p><w:r><w:t>Skills</w:t></w:r></w:p></w:tc>"
        "<w:tc><w:p><w:r><w:t>Rust, Go, SQL</w:t></w:r></w:p></w:tc>"
        "</w:tr></w:tbl>",
    ])
    document = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<w:document xmlns:w="{w}"><w:body>{body}</w:body></w:document>'
    )
    content_types = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Override PartName="/word/document.xml" '
        'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
        "</Types>"
    )
    rels = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        '<Relationship Id="rId1" '
        'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" '
        'Target="word/document.xml"/></Relationships>'
    )
    path = HERE / "resume.docx"
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in [
            ("[Content_Types].xml", content_types),
            ("_rels/.rels", rels),
            ("word/document.xml", document),
        ]:
            info = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, data)


def main():
    (HERE / "resume.pdf").write_bytes(text_pdf())
    (HERE / "scanned.pdf").write_bytes(scanned_pdf())
    docx()
    (HERE / "resume.txt").write_bytes(b"\xef\xbb\xbf" + "\r\n".join(RESUME_LINES).encode("utf-8") + b"\r\n")
    (HERE / "notes.md").write_text(
        "# Cutover runbook\n\n"
        "## Retries\n\n"
        "- Use exponential backoff with jitter, at most 5 attempts.\n"
        "- Send an idempotency key with every charge so a retry is never taken twice.\n\n"
        "## Rollback\n\n"
        "Switch the feature flag off; accounts fall back to the legacy biller within a minute.\n",
        encoding="utf-8",
        newline="\n",
    )
    (HERE / "tiny.txt").write_text("Just a few words.\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
