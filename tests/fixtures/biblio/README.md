# 出典の取得のテスト用の応答

- `crossref_work.json`、`openbd_*.json`、`arxiv_1706.03762.xml`、`ndl_*.xml` は 2026-12-13 に実際の API から取ったもの
- `gbooks_*.json` は、Google Books の応答の形 (2026-12-13 にキーつきで確かめたもの) に合わせて手で書いたもの (キーを含めないため)
- `arxiv_error.xml` は、arXiv API が不正な ID に返すエラー応答の形に合わせて手で書いたもの
- `page_*.html` は、実際のページのメタタグの値をもとに、`<head>` の要る部分だけを手で書いたもの
- `page_youtube*.html` は、2026-12-22 に YouTube の動画のページで見た microdata (`itemprop`) の値をもとに、要る部分だけを手で書いたもの
