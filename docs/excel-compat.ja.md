# Excel 互換性：Apache POI で読めないファイル

[English](excel-compat.md)

このページは読み込み機能を作る前の調査です。現在の Hoppin は `.xlsx` と `.xlsm` を [elixcee](https://github.com/kent-tokyo/elixcee) で読みます。`.xls`・`.xlsb`・`.ods` は引き続き Calamine です。

Apache Hop の Excel 処理（Microsoft Excel input / Excel writer）は Apache POI を使っている。Hoppin の Excel 読み込み（0.2.0、`hoppin-excel`）は [Calamine](https://github.com/tafia/calamine) を使う。このページでは、POI（つまり Hop）が読めない、または正しく扱えないファイルを挙げ、Calamine で読めるか、Hoppin が上に何を足す必要があるかをまとめる。結果表は、断り書きのある行を除き、すべて実際に読ませて確かめた。

## まとめ

Hop では読めず、Hoppin で読めるようにするもの:

- **Excel 5.0 / 95（BIFF5）の `.xls`**: POI は読み込みを拒否する。Calamine はファイルのコードページで文字を復号して読める。
- **Strict OOXML の `.xlsx`**（Excel の「Strict Open XML スプレッドシート」）: Hop のどちらのエンジンでも POI が拒否する。Calamine は読める。
- **`.xlsb`（バイナリブック）**: POI は拒否する。Calamine は読める。
- **和暦の日付書式**（`ggge"年"m"月"d"日"`、`[$-411]…`）: POI は日付ではなくシリアル値 `43586` を返す。Calamine はほとんどの場合日付として返し、残りは Hoppin の判定で補う。
- **大きな `.xlsx`**: POI のメモリ上で読む方式（Hop の既定エンジン）は 800 万セルで 4 GB を超えるヒープが必要。Calamine のセル単位の読み込みでは同じファイルを 23 MB で読める。
- **圧縮率の高いシート**: 圧縮後のサイズが 1 % 未満になる部分があると、POI は「Zip bomb detected」で止まる。Calamine は読める。Hoppin は圧縮率ではなく独自の上限で守る。
- **中身が Excel ではない `.xls`**（HTML の表、SpreadsheetML 2003 の XML、Shift_JIS の CSV に `.xls` の拡張子を付けたもの。日本の業務システムの出力に多い）: POI も Calamine も読めない。Hoppin は中身を判定して読む。

Hop と同等にするために Hoppin が足す必要があるもの: **パスワード付きブック**。Hop はパスワードを指定すれば復号できるが、Calamine はパスワード付きであることを検出して止まる。

## 検証方法

- **POI 6.0.0**: Hop の `main` ブランチで使われているバージョン（[`lib/pom.xml`](https://github.com/apache/hop/blob/main/lib/pom.xml)）。Hop の 2 つの Excel エンジンに合わせて 2 通りで試した:
  - *usermodel*: `WorkbookFactory.create(file, password, readOnly)`。Hop の既定エンジン「Excel XLSX, XLS」と同じ。日付の判定は `DateUtil.isCellDateFormatted`。
  - *ストリーミング*: `XSSFReader` + `XSSFReader.getSharedStringsTable()` + SAX。Hop の「Excel XLSX (Streaming)」エンジンと同じ処理（[`StaxPoiSheet.java`](https://github.com/apache/hop/blob/main/plugins/transforms/excel/src/main/java/org/apache/hop/pipeline/transforms/excelinput/staxpoi/StaxPoiSheet.java)）。
- **Calamine 0.40.0**（2026 年 12 月時点の crates.io 最新版）。`open_workbook_auto` + `worksheet_range`、ストリーミングは `Xlsx::worksheet_cells_reader`。
- **ファイル**: LibreOffice / openpyxl で作った日本語のサンプルを XML レベルで加工したもの、および POI の [`test-data/spreadsheet`](https://github.com/apache/poi/tree/trunk/test-data/spreadsheet)（Apache-2.0）の古い形式のサンプル。
- **マシン**: 4 コア・メモリ 15 GB の Linux クラウドコンテナ。時間は読み込み方式どうしの比較用。プロジェクトの性能基準機は Mac M4 16GB。

## 結果

✅ 正しく読める・⚠️ 読めるが値が違う、または追加の処理が必要・❌ 読めない

| # | ケース | POI usermodel（Hop 既定） | POI ストリーミング（Hop Streaming） | Calamine 0.40 | Hoppin に必要なこと |
|---|---|---|---|---|---|
| 1 | Excel 5.0/95 の `.xls`（BIFF5） | ❌ `OldExcelFormatException: … POI only supports BIFF8` | ❌（xlsx のみ） | ✅（`CODEPAGE` レコードを使用。`force_codepage` で上書き可） | `CODEPAGE` が誤っている・無いファイル用のコードページ指定（CP932 / CP936 / CP949 / CP950）。CJK の BIFF5 フィクスチャ |
| 2 | Excel 2.x〜4.0 のワークシート（BIFF2〜4、OLE コンテナなし） | ❌ `unsupported file type: BIFF4` | ❌ | ❌ `Invalid CFB file` | 優先度低。分かりやすいエラーメッセージ。実際に使う人がいれば読み込みも |
| 3 | Strict OOXML の `.xlsx` | ❌ `Strict OOXML isn't currently supported`（[bug 57699](https://bz.apache.org/bugzilla/show_bug.cgi?id=57699)） | ❌ 同じ | ✅（作成したファイルと POI の `sample.strict.xlsx`） | フィクスチャとテストのみ |
| 4 | `.xlsb` | ❌ `XLSBUnsupportedException` | ❌ | ⚠️ `testVarious.xlsb` は ✅、POI の `Simple.xlsb` は ❌ `Unrecognized sheet relationship id` | `Simple.xlsb` を調べて Calamine 本体で修正 |
| 5 | `.ods` | ❌（Hop は別の ODFDOM エンジンを使う） | ❌ | ⚠️ 日付が ISO 形式の文字列（`DateTimeIso`）で返る | ISO 形式の日付を日付・タイムスタンプ列に変換 |
| 6 | 大きな `.xlsx`: 100 万行 × 8 列、共有文字列 20 万、59 MB | ❌ `-Xmx2g`・`-Xmx4g` でメモリ不足。`-Xmx8g` で ✅（ヒープ 4.7 GB、32 秒） | ✅ ヒープ 116 MB、22 秒 | ✅ `worksheet_range`: 572 MB、5.3 秒。✅ セル単位: **23 MB、5.1 秒** | セル単位で読み、Arrow のレコードバッチで出力 |
| 7 | 圧縮率の高い部分（元の 0.35 % に圧縮。書式だけの空セル） | ❌ `Zip bomb detected!`（`ZipSecureFile` の最小展開比 1 %） | ❌ 同じ | ✅ | 圧縮率ではなく独自の上限（展開後サイズ・セル数、設定可）と分かりやすいエラー |
| 8 | パスワード付き `.xlsx`（Agile 暗号化） | ✅ パスワード指定で読める（Hop に入力欄あり） | ✅（先にファイル全体を復号） | ❌ `Workbook is password protected`（`.xls`・`.xlsb`・`.ods` でも検出のみ） | **Hop との差**: 復号（xlsx の Agile / Standard、xls の RC4 / CryptoAPI）。パスワードはオプションまたは環境変数で指定 |
| 9 | 和暦の日付書式 `ggge"年"m"月"d"日"`、`[$-411]ggge…` | ⚠️ 日付と判定されず `43586` を返す | ⚠️ 同じ（`DateUtil.isADateFormat`） | ✅ | — |
| 9b | 元年表記のロケールコード付き和暦 `[$-1030411]ggge…`（LibreOffice が書き出す形） | ⚠️ `43586` | ⚠️ | ⚠️ `43586` | Hoppin 独自の日付書式判定（LCID・暦の接頭辞、`g` / `e` / `r`、`[DBNum…]`）。Calamine 本体にも提案 |
| 9c | `yyyy"年"m"月"d"日"` | ✅ | ✅ | ✅ | — |
| 10 | 共有文字列のふりがな（`rPh`） | ✅ | ✅（`SharedStringsTable`） | ✅（`rPh` を読み飛ばす） | ふりがなを値に混ぜない。注: POI の `ReadOnlySharedStringsTable`（`XLSX2CSV` や POI ベースの多くのツールが使う）は既定でふりがなを含め、`得意先 トクイサキ` になる |
| 11 | 1904 年日付システム | ✅ | ⚠️ 未対応。1904 のフラグなしで `DateUtil.getJavaDate(value, tz)` を呼ぶ（ソースを読んで確認、実行はしていない）ため、日付が 1,462 日ずれるはず | ✅ | フィクスチャとテストのみ |
| 12 | 他ツールが作るファイル: `r` 属性のないセル、リレーションの絶対パス、パーツ名の大文字小文字の違い | ✅ | ✅ | ✅ | フィクスチャとテストのみ |
| 13 | 中身が HTML の表（Shift_JIS）の `.xls` | ❌ `unsupported file type: HTML` | ❌ | ❌ `Invalid CFB file` | 中身を判定し、文字コードを判定して HTML の表として読む |
| 14 | 中身が SpreadsheetML 2003 XML の `.xls` | ❌ `unsupported file type: XML` | ❌ | ❌ | 小さな SpreadsheetML 2003 リーダー |
| 15 | 中身が CSV / TSV（CP932）の `.xls` | ❌ `unsupported file type: UNKNOWN` | ❌ | ❌ | 中身を判定して `hoppin-csv` に渡す（0.1.0 の文字コード判定を使う） |

実行はしていないが POI のドキュメントで分かっていること: POI には、正しいが大きいファイルを止める安全上限がほかにもある。1 レコード・1 回の確保の上限（`IOUtils.setByteArrayMaxOverride`、`setMaxRecordLength`）、テキストの最大サイズ（`ZipSecureFile.setMaxTextSize`、約 1,000 万文字）、エントリの最大サイズなど。[POI の設定](https://poi.apache.org/components/configuration.html)、[POI 5.2.3 を使う製品での例](https://document.intra-mart.jp/library/iap/public/setup/iap_setup_guide/texts/appendix/apache_poi_523.html)を参照。

## Hoppin が Calamine の上に足すもの

0.2.0 での優先順:

1. **ストリーミング読み込み**: 範囲全体ではなく `worksheet_cells_reader` で読み、大きなシートでもメモリを一定に保つ（#6）。出力は Arrow のレコードバッチ。
2. **パスワード付きブック**（#8）: Hop との唯一の差。Calamine で開く前に復号する。候補は `office-crypto` クレート、または MS-OFFCRYPTO の Agile / Standard（xlsx）と RC4 / CryptoAPI（xls）の自前実装。パスワードは `--password-env` や設定で渡し、コマンドラインに平文で書かせない。
3. **CJK の日付書式の判定**（#9b）: 表示形式の独自判定。元号のトークン、LCID・暦の接頭辞（`[$-411]`、`[$-1030411]`）、`[DBNum1-3]`、中国語・韓国語の日付リテラル（`年月日`、`년월일`）。修正は Calamine 本体にも送る。
4. **中身が Excel ではない `.xls` の判定**（#13〜15）: 先頭のバイトで判定（OLE / zip / `<html` / `<?xml` + `urn:schemas-microsoft-com:office:spreadsheet` / テキスト）して、合うリーダーに渡す。CSV は `hoppin-csv` で読む。
5. **古い `.xls` のコードページ指定**（#1）: `--xls-codepage 932` を Calamine の `force_codepage` に渡す。
6. **独自の安全上限**（#7）: 展開後サイズとセル数の上限（設定可）。エラーには上限と設定名を出す。
7. **形式ごとの値の正規化**: ODS の ISO 日付（#5）、1904 年日付システム（#11）、ふりがなを値に混ぜない（#10）。
8. **本体への還元**: Calamine が `Simple.xlsb` を読めない問題を報告・修正（#4）。Hoppin では対応済み: このファイルは Excel 2007 Beta 2 で作られ、`BrtBundleSh` レコードのリレーションシップ ID の前に 4 バイト余分な欄がある。Calamine が "Unrecognized sheet relationship id" を返したとき、Hoppin はパッケージの複製をメモリ上で作り、そのレコードを書き直して読む（`xlsbfix.rs`）。本体へはまだ報告していない。

0.2.0 の後: BIFF2〜4 のワークシート（#2）、ふりがなを別の列として出す機能（日本語の名前の並べ替えに使える）。

Excel への書き出しは実装済み: `.xlsx` 出力（`hoppin convert … out.xlsx` とエンジンの `XlsxSink`）は elixcee のストリーミング書き込みを使い、日付は日付セル、見出し行は太字・固定・フィルター付き、列幅は CJK 文字を 2 文字分として計算し、既定フォントは `--lang` か列名から CJK 向けのものを選ぶ。

### 実装状況

`hoppin-excel` に実装済み（`hoppin inspect` でスプレッドシートを読める）: 1（出力は行単位で、Arrow のバッチはまだ。`.xls` と `.ods` は範囲全体で読む）、3、4、5、6（セル数の上限 `--max-cells`）、7。2 は `.xlsx` / `.xlsm` / `.xlsb` に対応（Agile / Standard 暗号化。`office-crypto` クレートを使う。パスワードは `--password-env 変数名` で渡す。復号したパッケージはメモリに置く）。`.xls`（RC4 と RC4 CryptoAPI。Hoppin 自身のコード `xlscrypt.rs` で復号する。Excel 既定のパスワード `VelvetSweatshop` で保護されたファイルはパスワードなしで開く。XOR 難読化は分かりやすいエラーにする）にも対応。未実装: 8。

レイアウトの指定（特記のない限り全形式）: `--header-rows N` は複数のヘッダー行を 1 つの列名にまとめる（`売上_数量`）。`--data-start N` はデータより上の行を飛ばす。`--range B3:F200` はそのセルだけを読む（`B3:F` は最終行まで、`A:F` は列全体。見出し行は範囲の中で探し、行番号はシートのまま）。`--merged fill` は結合範囲の値を範囲内の全セルに入れる。`--skip-hidden` は非表示の行・列を除く。結合範囲と非表示行は、`.xlsx` ではワークシートの XML から（セル値を除いてもう一度読む）、`.xls` では `MERGEDCELLS`・`ROW`・`COLINFO` レコードから取る。`.xlsb` と `.ods` では、この 2 つの指定は分かりやすいエラーになる。数式セルは POI と同じく、ファイルに保存された値を読む。`hoppin inspect` は値が保存されていない数式セル（openpyxl など計算しないツールが書いたファイル）の数を表示する。これらは空として読まれる。`.xls`・`.ods`・暗号化ブックは全体を読むので、推定メモリが `--max-memory`（既定 2 GB）を超えると分かりやすいメッセージで止める。`.xlsx` と `.xlsb` はストリーミングで読むので制限しない。

実装中に見つけた問題: Calamine 0.40 は Excel 95（BIFF5）の `FORMAT` レコードの文字列長を 16 ビットとして読む（BIFF5 では 8 ビット）。書式文字列が欠けて、ただの数値が日付になる（POI の `testEXCEL_95.xls` で 1、2、3 が 1900-01-01、1900-01-02… になる）。また Calamine は `.xls` のセルがどの書式を使うかを返さない。そこで Hoppin は `.xls` の `FORMAT`・`XF`・セルのレコードを自分で読み、セルごとに独自の判定で日付か数値かを決める。これで `.xls` の和暦書式も日付として読める。Calamine 本体に [tafia/calamine#870](https://github.com/tafia/calamine/issues/870) として報告し、修正を [tafia/calamine#873](https://github.com/tafia/calamine/pull/873) で提案済み。

## フィクスチャ計画

置き場所は `fixtures/excel/`。期待する値（シート名、ヘッダー、セルの値、エラー）は `crates/hoppin-excel/tests/fixtures.rs` に書く。各ファイルの作り方は `fixtures/excel/README.md` にある。

| フィクスチャ | ケース | 入手元 |
|---|---|---|
| `ja_basic.xlsx` / `ja_basic.xls` / `ja_basic.ods` | 日本語の見出しと値。IBM 拡張漢字（髙、﨑）や ① を含む | 作成（LibreOffice / openpyxl） |
| `ja_era_dates.xlsx` | #9、#9b、#9c: `ggge`、`[$-411]`、`[$-1030411]`、`[DBNum1]`、`yyyy年m月d日` | 作成 |
| `zh_ko_dates.xlsx` | 中国語・韓国語の日付書式と LCID（`[$-804]`、`[$-404]`、`[$-412]`） | 作成 |
| `date1904.xlsx` | #11 | 作成 |
| `strict.xlsx` | #3 | 作成（名前空間の書き換え）+ POI の `sample.strict.xlsx` |
| `phonetic.xlsx` | #10 | 作成 + POI の `51519.xlsx` |
| `tool_quirks_*.xlsx` | #12: `r` 属性なし、リレーションの絶対パス、パーツ名の大文字小文字の違い | 作成 |
| `high_ratio.xlsx` | #7 | 作成（圧縮後 36 KB なのでリポジトリに入れる） |
| `encrypted_agile.xlsx` / `encrypted_rc4.xls` | #8、パスワード `hoppin` | 作成（`msoffcrypto-tool`） |
| `biff5_*.xls` | #1。CP932 のファイルを含む | POI の `testEXCEL_95.xls`。日本語の Excel 95 の実ファイルが必要（下記） |
| `biff4.xls` | #2（エラーメッセージのテスト） | POI の `testEXCEL_4.xls` |
| `*.xlsb` | #4 | POI の `testVarious.xlsb`、`Simple.xlsb` |
| `fake_html.xls` / `fake_spreadsheetml.xls` / `fake_csv_sjis.xls` | #13〜15 | 作成 |
| `large.xlsx`（100 万 × 8） | #6、メモリ上限のテスト | テスト時にスクリプトで作成。リポジトリには入れない |

ルール:

- POI から持ってきたファイルは名前を変えず、`fixtures/excel/NOTICE` に記載する（Apache-2.0）。
- 作成するファイルは 1 本のスクリプト（`fixtures/excel/generate.py`）で作り直せるようにする。1 MB を超えるものはリポジトリに入れない。
- 実際の業務ファイルは、持ち主の許可を得て匿名化したものだけを使う。
- 大きなファイルのテストは `main` の CI の別ジョブで実行し（PR ごとには実行しない）、ピークメモリが決めた上限を超えたら失敗にする。

### 実際のファイル

ネット上で見つけた公開ファイルは、URL・SHA-256・ライセンス・出典表記とともに [`fixtures/excel/real-world.toml`](../fixtures/excel/real-world.toml) に記録する。リポジトリには入れず、テストは `HOPPIN_REAL_FIXTURES=1` のときにダウンロードしてハッシュを確認し、`target/real-fixtures/` にキャッシュする。再利用を認めるライセンスのファイルだけを載せる。実行は `HOPPIN_REAL_FIXTURES=1 cargo test -p hoppin-excel --test real_world`。

| ファイル | 実際の形式 | ケース | ライセンス |
|---|---|---|---|
| 厚生労働省「平成10年 人口動態統計（確定数）の概況」（[ページ](https://www.mhlw.go.jp/www1/toukei/10nenfix_8/mokuji-k.html)、`dl.xls`、157 KB） | Excel 5.0/95（BIFF5）、`CODEPAGE` = 932 | #1 | 公共データ利用規約（PDL1.0、CC BY 4.0 互換） |

1998〜2000 年ごろの官公庁の統計ページには BIFF5 のファイルが多い。形式はファイルのバイト列で確認した（OLE のストリーム名が `Workbook` ではなく `Book`）。

中身が HTML の `.xls` で公開されているものはまだ見つかっていない。主に社内の業務システムが出力するため。他のツールの利用者からも報告がある（例: [KNIME のどのリーダーでも読めなかったファイル](https://forum.knime.com/t/html-file-to-be-read-on-excel-reader/89481)、[xlrd の "Expected BOF record" エラー](https://www.python.org/pipermail/python-list/2021-September/903932.html)）。再利用できるライセンスの実ファイルが見つかるまで、#13〜15 は作成したファイルで試す。

## 出典

- Apache Hop: [Microsoft Excel input](https://hop.apache.org/manual/next/pipeline/transforms/excelinput.html)（エンジン、パスワードの扱い）、[`lib/pom.xml`](https://github.com/apache/hop/blob/main/lib/pom.xml)（POI 6.0.0）、[`StaxPoiSheet.java`](https://github.com/apache/hop/blob/main/plugins/transforms/excel/src/main/java/org/apache/hop/pipeline/transforms/excelinput/staxpoi/StaxPoiSheet.java)
- Apache POI: [FAQ](https://poi.apache.org/help/faq)（対応は BIFF8 のみ）、[設定と上限](https://poi.apache.org/components/configuration.html)、[bug 57699（Strict OOXML）](https://bz.apache.org/bugzilla/show_bug.cgi?id=57699)、[bug 58499（zip bomb の誤検知）](https://bz.apache.org/bugzilla/show_bug.cgi?id=58499)、[test-data](https://github.com/apache/poi/tree/trunk/test-data/spreadsheet)
- Calamine: [README 0.36](https://docs.rs/crate/calamine/0.36.1/source/README.md)（対応形式、暗号化された部分は非対応）、0.40.0 のソース（`xls.rs` の BIFF2〜5 と `CODEPAGE`、各形式のパスワード検出、`xlsx` での `rPh` の読み飛ばし）
