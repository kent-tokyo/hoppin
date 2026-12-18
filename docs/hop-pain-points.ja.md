# Apache Hop の不満点と Hoppin での対応

[English](hop-pain-points.md) | 日本語

Apache Hop の公開 issue を調べ、Hoppin が何をどのバージョンで改善すべきかを決めるための調査メモです。下の対応策はすべて [ROADMAP_ja.md](../ROADMAP_ja.md) の具体的な項目になっています。

> 「バージョン」列と本文中のバージョン番号は、Apache Hop への追従を優先する組み替え（2026-12-16）より前のロードマップのものです。項目自体は変わらず、現在どの Phase に入っているかは [ROADMAP_ja.md](../ROADMAP_ja.md) を参照してください。

## 調査方法

- 対象: [github.com/apache/hop/issues](https://github.com/apache/hop/issues)。2026-12-16 に GitHub の公開検索 API で取得。この時点で **issue 4,019 件**（オープン 233 件、`bug` ラベル 565 件）、**PR 5,599 件**。2022 年末より前の issue は Apache JIRA（`HOP-` キー）にあり、ここでは数えていません。
- カテゴリごとにキーワードで issue の**タイトル**を検索しました（キーワードは下表の後に記載）。件数はキーワードの一致数で、人手で分類したものではありません。1 件が複数のカテゴリに入ることも、無関係な issue が混ざることもあるため、規模感として見てください。
- 代表 issue はコメント数と、利用者が困っている内容がはっきり分かるものを基準に選びました。多くはクローズ済みです。個々が直ったかではなく、どの種類の問題が繰り返し起きているかを見ています。
- 読み取りのみの調査で、Apache Hop プロジェクトには何も投稿していません。

## まとめ

| # | カテゴリ | タイトル一致数 | 典型的な問題 | Hoppin の対応 | バージョン |
|---|---|---:|---|---|---|
| 1 | 性能・メモリ・ハング | 51 + 43 | ヒープ不足、Kettle より遅い、ハング・デッドロック | メモリ上限のあるストリーミング、デッドロックしない設計、CI でのベンチマーク | 0.1.0 → 1.0.0 |
| 2 | 起動・Java・インストール | 15 + 78 | GUI の起動が遅い、OS ごとの JVM / SWT / ドライバ問題 | JVM 不要のネイティブ単一バイナリ、ドライバ内蔵 | 0.1.0 |
| 3 | CSV・テキストファイル | 77 | 項目内の改行、null 文字列、「ファイルなし」を黙って通す | RFC 4180 準拠リーダー、明示的な null ルール、一致ファイルなしはエラー | 0.1.0 |
| 4 | 文字コード・CJK・文字化け | 12 | 中国語の文字化け、文字コード設定が無視される | CJK ファースト の文字コード層、全コンポーネントで設定を尊重 | 0.1.0 |
| 5 | 数値・日付・ロケール・null | 33 + 19 + 45 | UI 言語で小数点記号が変わる、指数表記、OS で null の扱いが違う | ロケールに依存しないデータ、正確な小数、null ルールを 1 つに | 0.1.0 |
| 6 | Snowflake・DB ローダー | 18 + 94 | 識別子の大文字小文字が失われる、ステージファイル、タイムスタンプ、接続リーク | 識別子を常に引用、圧縮してステージへ、TZ テスト、トランザクションの後始末 | 0.2.0 |
| 7 | 秘密情報 | 53 | パスワードが平文、暗号化値を変数で使えない | 環境変数・鍵ファイルから読み、ログではマスク | 0.2.0 |
| 8 | 変数・パラメータ | 228 | 解決順序が不明確、パラメータが渡らない、リグレッション | 優先順位を 1 つに明文化、`${VAR:-default}`、`hoppin vars` | 0.3.0 |
| 9 | エラー処理・ログ | 94 + 103 | 不親切なエラー、黙って失敗、「実行中」のまま止まる | ファイル・行・列付きのエラー、JSON の実行結果、終了コード | 0.3.0 → 1.0.0 |
| 10 | GUI・UX | 404 | GUI のフリーズ、キャンバスが重い、HiDPI / Wayland | Web UI、重い処理は UI スレッド外、キャンセルできるプレビュー | 0.4.0 |
| 11 | アップグレード・リグレッション・移行 | 91 + 45 | マイナー版間で挙動が変わる、PDI 取り込みの漏れ | 出力のゴールデンファイル回帰テスト、移行レポート | 0.5.0 |
| 12 | Docker・サーバー・デプロイ | 46 | root で動くイメージ、脆弱性、グレースフルシャットダウンなし、サーバーのメモリ増加 | 最小の非 root イメージ、SIGTERM 対応、ヘルスチェック | 1.0.0 |
| 13 | Excel / Apache POI | 38 | [excel-compat.ja.md](excel-compat.ja.md) を参照 | — | 0.2.0 |

検索キーワード: (1) `slow, performance, memory, OutOfMemory, leak` + `hang, freeze, frozen, stuck, deadlock`、(2) `startup, start up, launch, takes long` + `java, JDK, JRE, hop-gui.sh, install`、(3) `csv, text file`、(4) `encoding, charset, UTF-8, BOM, Chinese, Japanese`、(5) `date, timestamp, timezone, decimal, number format` + `precision, decimal, scientific notation, BigNumber, locale` + `null, empty string`、(6) `snowflake` + `bulk load, bulk loader, table output, insert update, batch`、(7) `password, secret, encrypt, credentials`、(8) `variable(s), parameter(s)`、(9) `error handling, NullPointerException, NPE, exception` + `logging, log`、(10) `GUI, canvas, dialog, UI, hop web`、(11) `upgrade, upgrading, regression, no longer` + `kettle, PDI, migration, import`、(12) `docker, kubernetes, container, helm`、(13) `excel, POI, xlsx`。

## 1. 性能・メモリ・ハング

- [#5819](https://github.com/apache/hop/issues/5819) Java ヒープ不足、[#4234](https://github.com/apache/hop/issues/4234) Insert/Update で Oracle のメモリ使用量が急増、[#2796](https://github.com/apache/hop/issues/2796) `object_timeout_minutes` を設定しても Hop Server のメモリが増え続ける。
- [#6265](https://github.com/apache/hop/issues/6265) Filter Rows が Pentaho Kettle より遅い、[#6239](https://github.com/apache/hop/issues/6239) レベル判定なしの `logRowLevel` で大幅に遅くなる、[#2235](https://github.com/apache/hop/issues/2235) 大きな zip の展開が極端に遅い。
- [#5366](https://github.com/apache/hop/issues/5366) 行数制限を付けても大きなテーブルのプレビューがハング、[#9713](https://github.com/apache/hop/issues/9713) Hop 2.20 でループを含む並列ワークフローがハング、[#5454](https://github.com/apache/hop/issues/5454) 成功後もパイプラインが「実行中」のまま。
- 設計上のデッドロック: [#3740](https://github.com/apache/hop/issues/3740)（Stream Lookup）と [#4514](https://github.com/apache/hop/issues/4514)（Merge Join）は、デッドロックを「ドキュメントに書く」ことで閉じられた。[#7752](https://github.com/apache/hop/issues/7752) は修正案。

**Hoppin。** バッファに上限のあるストリーミング読み込みで、ファイルサイズに応じてメモリが増えないようにします（目標: 10 GB の CSV を 512 MB 以下）。無効なログレベルのコストはゼロにします。プレビューは行数制限を読み込み元まで渡し、キャンセルできます。ルックアップと結合はデッドロックが起きない設計にします（ルックアップ側を先に読み切る、または上限付きチャネルでのソートマージ）。0.1.0 から Hop との速度比較を CI で実行します。

## 2. 起動・Java・インストール

- [#9153](https://github.com/apache/hop/issues/9153) GUI の起動時間改善、[#9775](https://github.com/apache/hop/issues/9775) AppCDS で Java を起動、[#9150](https://github.com/apache/hop/issues/9150) log4j2 をバックグラウンドで起動。起動時間は継続中の課題です。
- [#3172](https://github.com/apache/hop/issues/3172) Mac M1/M2 での実行、[#5701](https://github.com/apache/hop/issues/5701) と [#3082](https://github.com/apache/hop/issues/3082) Debian / GNOME Wayland での SWT 画像エラー、[#4619](https://github.com/apache/hop/issues/4619)「X11 を使うよう案内する」、[#6041](https://github.com/apache/hop/issues/6041) Windows Server で GUI が応答しない。
- [#1904](https://github.com/apache/hop/issues/1904) `ClassNotFoundException: org.gjt.mm.mysql.Driver`、[#2488](https://github.com/apache/hop/issues/2488) JDBC ドライバが入っているか表示してほしい、[#4050](https://github.com/apache/hop/issues/4050) 依存関係の衝突による BigQuery の `NoSuchMethodError`、[#7964](https://github.com/apache/hop/issues/7964) Mac では Snowflake JDBC v5 以上が必要。

**Hoppin。** OS ごとにネイティブの単一バイナリで、JVM も SWT も利用者が入れるドライバも不要です。Snowflake は内蔵クライアントを使うので、合わせるべき JDBC jar がありません。目標はロードマップどおり CLI 起動 100 ms 以下、サーバー起動 1 秒以下。`hoppin doctor`（0.1.0）でバージョン、OS、使えるコネクタを表示し、「ドライバは入っている？」をすぐ確認できるようにします。

## 3. CSV・テキストファイル

- [#4022](https://github.com/apache/hop/issues/4022) 項目内に改行があるデータを Text file input で読めない、[#7301](https://github.com/apache/hop/issues/7301) CSV Input の「Get Fields」とプレビューで `Unknown type None`。
- [#5725](https://github.com/apache/hop/issues/5725) Text file input が null 文字列を保持しない、[#4303](https://github.com/apache/hop/issues/4303) 出力に末尾の空白、[#5028](https://github.com/apache/hop/issues/5028) 出力で日付書式が無視される。
- [#5118](https://github.com/apache/hop/issues/5118) ファイルが未選択・見つからなくても警告が出ない、[#2059](https://github.com/apache/hop/issues/2059) 圧縮 CSV（gzip）対応、[#4558](https://github.com/apache/hop/issues/4558) 同時書き込み、[#6865](https://github.com/apache/hop/issues/6865) CSV Input がメタデータのスキーマを保存しない。

**Hoppin（0.1.0）。** RFC 4180 準拠（引用符内の改行、二重引用符）を実ファイルでテストします。型推論は「不明」な型を返さず、文字列にフォールバックします。ファイルパターンに一致するファイルが 1 つもない実行は、既定でエラーにします（月の扱いの `--on-missing` と同じ考え方）。gzip 入力に対応します。null の表記は明示的なオプションにし、指定がない限り値をトリムしません。

## 4. 文字コード・CJK・文字化け

タイトル一致は 12 件だけですが、それ自体が発見です。Hop の issue は英語が前提で、文字化けに当たった CJK の利用者は issue を書かずに回避していると考えられます。それでも見つかったものは示唆的です。

- [#3590](https://github.com/apache/hop/issues/3590)（コメント 11 件）リモートの実行結果を見ると、中国語を含むワークフローが文字化けする。
- [#3159](https://github.com/apache/hop/issues/3159) すべて中国語で書かれた issue（Kettle のステップが Hop にない）。CJK の利用者はいるが、通常の経路の外にいる。
- [#6666](https://github.com/apache/hop/issues/6666) SQL アクションが UTF-8 の SQL ファイルを読むとドイツ語のウムラウトが化ける、[#5222](https://github.com/apache/hop/issues/5222)「Get data from XML」が文字コード設定を無視して常に UTF-8 を使う、[#5805](https://github.com/apache/hop/issues/5805) REST クライアントの応答の文字コード、[#9745](https://github.com/apache/hop/issues/9745) ファイルメタデータの文字列項目に `Charset` オブジェクトが入る。

パターンは「文字コードの設定はあるが、すべてのコンポーネントがそれを尊重しているわけではなく、黙ってプラットフォームの既定値に戻る経路がある」ことです。

**Hoppin（0.1.0）。** すべての読み込み（CSV、SQL ファイル、後の JSON/XML、HTTP 応答）が使う文字コード層を 1 つにします。プラットフォーム既定の文字コードはどこでも使わず、すべての OS で既定は UTF-8（BOM 検出あり）です。変換できない文字は報告し、黙って置き換えません。CJK 正確性テスト（ja / zh-Hans / zh-Hant / ko の往復）は 3 OS すべてで実行します。サーバーとリモート実行の結果は最初から最後まで UTF-8 です（[#3590](https://github.com/apache/hop/issues/3590) のケース）。

## 5. 数値・日付・ロケール・null

- [#2814](https://github.com/apache/hop/issues/2814)（コメント 14 件）GUI の言語を変えると小数点記号も変わる。
- [#6111](https://github.com/apache/hop/issues/6111) 数値が指数表記で書き出され、後段で精度が落ちる、[#9677](https://github.com/apache/hop/issues/9677) SQL file output が `INSERT` にロケール書式の数値と日付を書く、[#9678](https://github.com/apache/hop/issues/9678) PostgreSQL バルクローダーがロケール依存の日付を書く。
- [#5947](https://github.com/apache/hop/issues/5947) Parquet の decimal を正しく読めない、[#8303](https://github.com/apache/hop/issues/8303) Oracle の `NUMBER(20,10)` が `BigNumber` ではなく `Number` と推論される（2.19 のリグレッション）、[#9302](https://github.com/apache/hop/issues/9302) スクリプトで BigNumber が切り捨てられる。
- [#7677](https://github.com/apache/hop/issues/7677) `HOP_EMPTY_STRING_DIFFERS_FROM_NULL=Y` が Windows では効くが Linux では効かない、[#2024](https://github.com/apache/hop/issues/2024) Null If が空の項目を null にしない、[#4227](https://github.com/apache/hop/issues/4227) 日付書式がロケールと合わないと Select で Hop がフリーズ。

**Hoppin（0.1.0）。** データの書式は UI 言語にも OS のロケールにも依存させません。読み込みと出力は明示した書式を使い、機械向けの出力（SQL、ステージファイル）は常にロケールに依存しない固定形式です。小数は正確に扱い（Arrow `Decimal128`）、浮動小数点にも指数表記にもしません。null と空文字のルールは 1 つで、どの OS でも同じにし、実行ごとに選べます。不正な日付は行エラーとして扱い、フリーズはさせません。和暦（令和など）はすでにロードマップにあります。

## 6. Snowflake・DB ローダー

- [#3247](https://github.com/apache/hop/issues/3247) Snowflake バルクローダーが常にステージファイルを消す（調査のための材料が残らない）、[#3781](https://github.com/apache/hop/issues/3781) スキーマ・テーブル名の小文字が保たれない、[#2298](https://github.com/apache/hop/issues/2298) 日付とタイムスタンプの書式が正しくない、[#2297](https://github.com/apache/hop/issues/2297) タイムスタンプを読むと null になる。
- [#4467](https://github.com/apache/hop/issues/4467) ステージ前に gzip 圧縮、[#3245](https://github.com/apache/hop/issues/3245) テーブルを TRUNCATE するオプション、[#4054](https://github.com/apache/hop/issues/4054) 接続を変数で管理、[#3158](https://github.com/apache/hop/issues/3158) 接続のキャッシュ。
- 一般的なテーブル出力: [#4002](https://github.com/apache/hop/issues/4002) 項目名が引用されない、[#6646](https://github.com/apache/hop/issues/6646) Oracle での真偽値変換、[#7257](https://github.com/apache/hop/issues/7257) null の真偽値のリグレッション（PostgreSQL）、[#5970](https://github.com/apache/hop/issues/5970) SQL 例外の後に接続がリーク、[#3510](https://github.com/apache/hop/issues/3510) 出力失敗後に DuckDB ファイルがロックされたまま。

**Hoppin（0.2.0）。** 識別子は常に引用し、大文字小文字を保ちます（日本語・中国語・韓国語や小文字のテーブル名も書いたとおりに扱う）。ステージへは圧縮してアップロードします。ステージファイルは成功時に削除し、失敗時は調査のために残します（設定可能）。`DATE`、`TIMESTAMP_NTZ / LTZ / TZ`、`BOOLEAN`、null の往復テストを行います。エラー時は必ず接続を閉じ、トランザクションをロールバックします。TRUNCATE / 全件入れ替えはロード方式で扱います（期間置換は現在、全件置換は 0.6.0）。

## 7. 秘密情報

- [#3309](https://github.com/apache/hop/issues/3309) 暗号化したパスワードを変数に入れたい、[#2241](https://github.com/apache/hop/issues/2241) 暗号化パスワードが MongoDB で使えない、[#3778](https://github.com/apache/hop/issues/3778) Move Files で SFTP パスワードが平文で必要、[#5097](https://github.com/apache/hop/issues/5097) Hop Web の認証でパスワードを暗号化したい、[#7143](https://github.com/apache/hop/issues/7143) GCP Secret Manager のライブラリがない。

**Hoppin（0.2.0）。** 認証情報は環境変数、鍵ファイル（Snowflake のキーペア）、OS のキーチェーンから読み、プロジェクトファイル・実行履歴・ログには書きません（マスク）。設定ファイルは秘密情報を名前で参照します。

## 8. 変数・パラメータ

2 番目に大きいカテゴリです（タイトル一致 228 件）。

- [#3454](https://github.com/apache/hop/issues/3454)（コメント 18 件）「変数式を解決するより良い方法」、[#5787](https://github.com/apache/hop/issues/5787) 変数の既定値リゾルバー。
- [#2802](https://github.com/apache/hop/issues/2802) リストにあっても値が未設定のパラメータは渡されない、[#2374](https://github.com/apache/hop/issues/2374) `hop-run` へのパラメータ受け渡し、[#8084](https://github.com/apache/hop/issues/8084) 2.18 → 2.19 のリグレッションで「サブパイプラインにパラメータ値を渡す」がパラメータを分離しなくなった。
- [#5226](https://github.com/apache/hop/issues/5226) 環境を切り替えても環境変数が置き換わらない、[#8187](https://github.com/apache/hop/issues/8187) 環境ファイルのパスでプロジェクト変数が解決されない、[#3324](https://github.com/apache/hop/issues/3324)（コメント 27 件）環境の設定ファイル編集でファイルダイアログがパスを前に付けてしまう。

**Hoppin（0.3.0）。** 優先順位を 1 つに決めて明文化します（CLI 引数 > 環境変数 > 環境ファイル > プロジェクトファイル > 既定値）。`${VAR:-default}` 構文を使い、既定値のない未定義の変数は空文字ではなくエラーにします。`hoppin vars` で解決後のすべての値とその出どころを表示します（秘密情報はマスク）。子の実行には明示したパラメータだけを渡し、親のスコープ全体は渡しません。Hop の変数の移行（0.5.0）も同じモデルに対応付けます。

## 9. エラー処理・ログ・可観測性

- [#7337](https://github.com/apache/hop/issues/7337) エラーホップが存在しない変換を指すと、不親切なエラーでパイプラインが開けない、[#3451](https://github.com/apache/hop/issues/3451) Dummy 変換でランダムに `NullPointerException`、[#5921](https://github.com/apache/hop/issues/5921) と [#5230](https://github.com/apache/hop/issues/5230) 特定の変換でエラー処理が効かない。
- [#7242](https://github.com/apache/hop/issues/7242) ログ用パイプラインが黙って失敗する、[#5461](https://github.com/apache/hop/issues/5461) 手動停止でログが欠ける、[#3861](https://github.com/apache/hop/issues/3861) Hop Server 上のパイプラインがほとんど情報なしに「Waiting」で止まる。
- [#8321](https://github.com/apache/hop/issues/8321)（コメント 27 件、ログで最も議論された issue）設定によるログ制御と可観測性ツールとの連携がない、[#6245](https://github.com/apache/hop/issues/6245) ERROR / WARN 行を強調したい、[#2965](https://github.com/apache/hop/issues/2965) Graylog にログを送りたい。

**Hoppin。** エラーには必ずファイル、シート、行、列と、失敗したルールを含めます（0.1.0）。実行結果はスキーマの決まった JSON で、プロセスの終了コードで成功・一部失敗・失敗を区別します（0.3.0）。黙って失敗しません。ロード履歴や Webhook が書けなかった場合も実行結果で報告します。実行ごとにレベルを選べる構造化 JSON ログと OpenTelemetry 出力（1.0.0）。

## 10. GUI・UX

タイトル一致 404 件のほとんどは個別のダイアログの話です。繰り返し出てくるテーマは次のとおりです。

- フリーズ: [#3655](https://github.com/apache/hop/issues/3655)「GUI がよくフリーズする」（コメント 12 件）、[#3139](https://github.com/apache/hop/issues/3139) パイプラインにエラーがあるとよくフリーズする、[#4259](https://github.com/apache/hop/issues/4259) Text file output の設定ミスで GUI がフリーズ、[#6456](https://github.com/apache/hop/issues/6456) 小数倍率のスケーリングでフリーズ。
- 遅さ: [#6216](https://github.com/apache/hop/issues/6216) と [#8887](https://github.com/apache/hop/issues/8887) リポジトリ全体の git status を UI スレッドで実行している、[#5952](https://github.com/apache/hop/issues/5952) キャンバスで変換を動かすと遅い。
- プラットフォームの UI 問題: [#4614](https://github.com/apache/hop/issues/4614) HiDPI のアイコン、[#4619](https://github.com/apache/hop/issues/4619) Wayland、[#3280](https://github.com/apache/hop/issues/3280) Linux でポップアップが動かせない。
- ダイアログの一貫性: [#8022](https://github.com/apache/hop/issues/8022) ダイアログが変更を検知しない、[#6099](https://github.com/apache/hop/issues/6099) Add / Browse ボタンが消えた（2.16）。

**Hoppin（0.4.0）。** Web UI はブラウザで動くので、HiDPI、スケーリング、Wayland はブラウザに任せられます。遅い処理は UI の経路に置きません。プレビュー、ファイル一覧、git status は進捗表示とキャンセルのできるバックグラウンド処理にします。入力チェックのエラーは画面を止めずにその場に表示します。UI の言語でデータの書式は変わりません（5 を参照）。

## 11. アップグレード・リグレッション・移行

- マイナー版間のリグレッション: [#8084](https://github.com/apache/hop/issues/8084)（2.18 → 2.19 パラメータ）、[#7257](https://github.com/apache/hop/issues/7257)（null の真偽値）、[#7520](https://github.com/apache/hop/issues/7520)（JGit、2.17 → 2.18.1）、[#6524](https://github.com/apache/hop/issues/6524)（REST の API キーヘッダー）、[#8216](https://github.com/apache/hop/issues/8216)（decimal のメタデータ、2.19）、[#9091](https://github.com/apache/hop/issues/9091)（新規ワークフローに Start アクションがない）、[#5076](https://github.com/apache/hop/issues/5076)（古いパイプラインを移行するとログレベルが変わる）。
- PDI / Kettle 取り込みの漏れ: [#3814](https://github.com/apache/hop/issues/3814) 実行設定がセットされない、[#4501](https://github.com/apache/hop/issues/4501) Simple Mapping のパラメータが失われる、[#7003](https://github.com/apache/hop/issues/7003) シーケンス名が読み込まれない、[#3821](https://github.com/apache/hop/issues/3821) Text file output の拡張子が欠ける、[#8496](https://github.com/apache/hop/issues/8496) HTTP client の型名の大文字小文字、[#5237](https://github.com/apache/hop/issues/5237) プロジェクトと環境のエクスポート / インポート。

**Hoppin。** 0.1.0 からゴールデンファイルの回帰テスト（入力 → 期待する Snowflake SQL と出力ファイル）を持ちます。挙動の変更はマイナーリリースでだけ行い、必ず CHANGELOG に書きます。Hop からの移行（0.5.0）では、複数の Hop 2.x バージョンの `.hpl` / `.hwf` サンプルでテストし、未対応の変換・オプション・パラメータ対応をすべて列挙する移行レポートを出し、移行前後の出力を比較します。

## 12. Docker・サーバー・デプロイ

- [#2561](https://github.com/apache/hop/issues/2561) Hop Web のイメージが root で動く、[#4852](https://github.com/apache/hop/issues/4852) 2.11 のイメージに脆弱性、[#5212](https://github.com/apache/hop/issues/5212) k8s で netty-tcnative のセグメンテーション違反。
- [#6403](https://github.com/apache/hop/issues/6403) Kubernetes 向けに Hop Server のグレースフルシャットダウン、[#4205](https://github.com/apache/hop/issues/4205) 長時間動くサーバーの REST API がワークフローを見つけられない、[#5362](https://github.com/apache/hop/issues/5362) Docker で REST API を有効にする方法、[#8045](https://github.com/apache/hop/issues/8045) リモートの負荷分散実行についての質問（コメント 13 件）。

**Hoppin（1.0.0）。** 単一バイナリから作る最小の非 root イメージで、CI でイメージをスキャンします。SIGTERM を受けたら実行中のロードを完了またはロールバックしてから終了します。ヘルスチェックとレディネスのエンドポイント。定期実行の CLI（0.3.0）は常駐サーバーを必要としません。

## 13. Excel / Apache POI

詳細は [excel-compat.ja.md](excel-compat.ja.md) で扱います。例: [#3221](https://github.com/apache/hop/issues/3221)、[#2025](https://github.com/apache/hop/issues/2025)、[#7250](https://github.com/apache/hop/issues/7250)、[#3670](https://github.com/apache/hop/issues/3670)、[#8907](https://github.com/apache/hop/issues/8907)、[タイトル検索の全件](https://github.com/apache/hop/issues?q=is%3Aissue+in%3Atitle+excel+OR+POI+OR+xlsx)。

## Hoppin での再現確認（2026-12-18）

2025-06〜2026-12 の Apache Hop のバグ報告（タイトルが「[Bug]」の約 530 件）から Hoppin にある機能のものを選び、小さなパイプライン・ワークフローで再現を試した。2 件が Hoppin にも該当し修正した。ほかは正しく動くことを確認した。

| Hop の issue | Hop の問題 | Hoppin |
|---|---|---|
| [#8071](https://github.com/apache/hop/issues/8071), [#7086](https://github.com/apache/hop/issues/7086) | JSON input: an empty file among several adds an empty row / keeps being read | **該当**（「同じ列が必要」で実行が失敗）。修正: 空ファイルは読み飛ばす |
| [#9041](https://github.com/apache/hop/issues/9041) | YAML input: only the first map of a list; NPE on a missing path or an empty file | リスト: OK。パスなし: 分かりやすいエラー。空ファイル: 上と同じ修正 |
| [#6111](https://github.com/apache/hop/issues/6111) | Numbers written in scientific notation lose precision | 出力: OK（指数表記にしない）。入力: **該当**、`cast` で `decimal` にすると `1.5E+05` をリジェクト。修正: `cast` と `to_number()` が正確に読む |
| [#9912](https://github.com/apache/hop/issues/9912), [#9954](https://github.com/apache/hop/issues/9954), [#5042](https://github.com/apache/hop/issues/5042) | Formula `IF` gives FALSE / 0.0 instead of NULL | OK: `if(c, null, n)` は NULL |
| [#9512](https://github.com/apache/hop/issues/9512), [#9299](https://github.com/apache/hop/issues/9299) | Percentile / standard deviation fail on a group without values | OK: NULL |
| [#9296](https://github.com/apache/hop/issues/9296) | Average with no exact decimal result fails | OK: 小数 10 桁 |
| [#9259](https://github.com/apache/hop/issues/9259) | Date + amount fails on NULL | OK: NULL |
| [#8593](https://github.com/apache/hop/issues/8593) | Negative numbers can't become integers | OK |
| [#9255](https://github.com/apache/hop/issues/9255), [#9045](https://github.com/apache/hop/issues/9045) | Tabs / non-breaking spaces not trimmed before a timestamp or number | OK |
| [#9301](https://github.com/apache/hop/issues/9301) | `lpad` / `rpad` loop forever with an empty filler | OK: 値はそのまま |
| [#9676](https://github.com/apache/hop/issues/9676) | `?` inside a literal or comment taken as a parameter marker | OK（`db-query`、`execute` でも） |
| [#4373](https://github.com/apache/hop/issues/4373), [#7990](https://github.com/apache/hop/issues/7990) | JSON input: empty string vs null, `null` read as text | OK: `""` は空文字、`null` は NULL |
| [#9032](https://github.com/apache/hop/issues/9032) | UTF-16 output writes a byte order mark on every write | OK: BOM は 1 つ |
| [#7316](https://github.com/apache/hop/issues/7316), [#8779](https://github.com/apache/hop/issues/8779) | Header missing with no rows; output folder not created | OK |
| [#9242](https://github.com/apache/hop/issues/9242) | HTTP download empties the target on an error | OK: 元のファイルを残す |
| [#9263](https://github.com/apache/hop/issues/9263), [#8800](https://github.com/apache/hop/issues/8800) | Copy / move files into a folder ignore “replace” and “remove source” | OK（`if-exists`） |
| [#9596](https://github.com/apache/hop/issues/9596), [#7395](https://github.com/apache/hop/issues/7395), [#3740](https://github.com/apache/hop/issues/3740), [#4514](https://github.com/apache/hop/issues/4514) | Group by output duplicated with 2 hops; hangs when one input feeds a group/join/lookup | OK: 1 つの入力から group-by + join + lookup に分岐した 30 万行が 2 秒 |
| [#9528](https://github.com/apache/hop/issues/9528) | Sorted merge ignores descending fields | OK: インポートで `desc` を保持 |
| [#9355](https://github.com/apache/hop/issues/9355) | `hop run` exits with 0 when the pipeline fails | OK: エラーで 1、リジェクトありで 2 |

### Pentaho Data Integration (Kettle)

Pentaho の公開トラッカー（[PDI プロジェクト](https://pentaho-public.atlassian.net/browse/PDI)、新しい順に 1,500 件のバグ報告、2018〜2024 年）でも同じ確認をした。1 件が Hoppin にも該当し修正した。

| PDI の issue | PDI の問題 | Hoppin |
|---|---|---|
| [PDI-19460](https://pentaho-public.atlassian.net/browse/PDI-19460), [PDI-19427](https://pentaho-public.atlassian.net/browse/PDI-19427) | Formula: power of a small value or a BigNumber is wrong | **該当**: `power(0.1, 3)` が `0.0010000000000000002`。修正: 整数の指数なら正確 |
| [PDI-18845](https://pentaho-public.atlassian.net/browse/PDI-18845), [PDI-17932](https://pentaho-public.atlassian.net/browse/PDI-17932), [PDI-17931](https://pentaho-public.atlassian.net/browse/PDI-17931) | CR-only line ends; empty row at CR/LF | OK |
| [PDI-19076](https://pentaho-public.atlassian.net/browse/PDI-19076) | Last line without a line break | OK |
| [PDI-18825](https://pentaho-public.atlassian.net/browse/PDI-18825) | Text `nullnull` read as NULL | OK（NULL になるのは空、`NULL`、`null`、`\N` だけ） |
| [PDI-18993](https://pentaho-public.atlassian.net/browse/PDI-18993), [PDI-18739](https://pentaho-public.atlassian.net/browse/PDI-18739) | Doubled quotes; a quote inside an unquoted value | OK |
| [PDI-19629](https://pentaho-public.atlassian.net/browse/PDI-19629) | Output doesn't enclose a value holding the separator | OK（`;` とタブ） |
| [PDI-19639](https://pentaho-public.atlassian.net/browse/PDI-19639) | Days between dates is never negative | OK: 後の日付が先なら `days_between` は負 |
| [PDI-19200](https://pentaho-public.atlassian.net/browse/PDI-19200), [PDI-19263](https://pentaho-public.atlassian.net/browse/PDI-19263) | JSON: large doubles fail | OK: 桁をそのまま保持 |
| [PDI-19275](https://pentaho-public.atlassian.net/browse/PDI-19275), [PDI-19016](https://pentaho-public.atlassian.net/browse/PDI-19016) | “Execute for every input row” runs once with zero rows | OK: `run-each` は何も実行しない |
| [PDI-19456](https://pentaho-public.atlassian.net/browse/PDI-19456), [PDI-19449](https://pentaho-public.atlassian.net/browse/PDI-19449), [PDI-19690](https://pentaho-public.atlassian.net/browse/PDI-19690) | Percentile / stddev / checksum fail on NULL | OK |
| [PDI-19525](https://pentaho-public.atlassian.net/browse/PDI-19525) | Group by on a timestamp key | OK |
| [PDI-18151](https://pentaho-public.atlassian.net/browse/PDI-18151) | Columns whose names differ only in case | OK: そのまま保持 |

## ロードマップへの反映

[ROADMAP_ja.md](../ROADMAP_ja.md) の 0.1.0、0.2.0、0.3.0、0.4.0、0.5.0、1.0.0 に具体的な項目を追加し、「（Hop の不満点）」と印を付けました。大きな変更点は次のとおりです。

1. **ロケールと null の扱いは 0.1.0 の作業**: 後回しにできる仕上げではありません。Hop ではデータが黙って壊れる原因になっています。
2. **すべてのコンポーネントが文字コード設定を尊重**し、コンポーネントごとにテストする: Hop が CJK の利用者を困らせているのはここです。
3. **変数の優先順位を 1 つにし、解決結果を表示するコマンド**を 0.3.0 で: Hop で 2 番目に大きいカテゴリです。
4. **0.1.0 から出力の回帰テスト**: マイナー版でのリグレッションは Hop で繰り返し出る不満です。
