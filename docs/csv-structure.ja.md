# 帳票形式のCSV

[English](csv-structure.md) | 日本語

CSVには帳票の印刷結果のようなファイルがあります。タイトル行、その下のヘッダー、
ページごとに繰り返されるヘッダー、末尾の合計と注釈などです。
`hoppin inspect --structure` は、何も変更せずにこの構造を表示します。

```console
$ hoppin inspect --structure sales.csv
File               sales.csv
Encoding           utf-8
Delimiter          comma (,)
Quote              "
Columns            商品コード, 商品名, 売上
Header             line 4
Data               4 rows, lines 5-9
Title lines        line 1, 2, 3
Repeated header    line 7
Notes below        line 10
Possible total     line 9
```

この構造で読み込むには、規則を保存して `convert` に渡します。

```sh
hoppin inspect --structure --structure-out sales.rules.json sales.csv
hoppin convert --structure sales.rules.json --reject left-out.csv sales.csv clean.csv
```

`--structure auto` はファイルごとに構造を推定します。毎月の処理には保存した
規則のほうが安全です。ヘッダーは文字列で探すため、行数が変わっても読めます。
ヘッダーがなくなった場合は処理を停止します。

## 除外するもの、しないもの

- ヘッダーより上のタイトル行、繰り返しヘッダー、末尾の注釈（値が1つ以下で、
  その値が文字列の行）は除外します。件数を表示し、`--reject` に理由付きで
  書き出します。終了コードは変わりません。
- **合計行は残します。** 「Possible total」として表示するだけです。
- 列数が合わない行は、`--structure` を使わない場合と同じく、ファイル末尾でも
  rejectになります。
- 2〜3行のヘッダーは、列ごとに `_`（`--header-join` で変更可）で連結します。
- ヘッダーが下にずれたファイルでは、ヘッダーより上のデータ行も残します。

## 制限

- `hoppin convert` のCSV出力のみです。パイプラインはまだ対応していません。
- 圧縮していないファイルのみです（gzipは非対応）。
- 区切り文字は `,` `;` タブ `|`、引用符は `"` と `'` です。エスケープ文字、
  空白で桁揃えした列、区切り文字の混在には対応していません。
