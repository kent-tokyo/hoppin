# Pentaho（Kettle）からの取り込み

[English](pentaho.md) | 日本語

Pentaho Data Integration からの移行の入り口です。`hoppin kettle analyze --json ./project` は `.ktr` と `.kjb` と子の参照を調べ、ファイルを書かずに試行変換の結果を報告します。試行変換できることは、動作が同じことを意味しません。

`hoppin kettle import file.ktr` は限られた変換ステップを取り込みます。CSV 入力（書式と引用の違いは移行メモに記録）、URL パラメーターを明示した静的なテーブル入出力、メタデータを変えないフィールドの選択とコピー、条件による行の振り分け、Group By（グループ化と空入力の違いは移行メモに記録）などです。`hoppin kettle import file.kjb` は、対応するローカルの子ジョブと変換も取り込みます。未対応のステップや、いくつかの実行設定があると取り込みを停止し、既存の出力ファイルは上書きしません。

共有接続を使う場合は `kettle analyze` と `kettle import` に `--shared-objects /path/to/shared.xml` を指定します。URL の既定値が付くのは、素の絶対パスを持つ SQLite 接続だけで、ほかは実行時に URL を指定します。生成した定義には変換メモが残るので、使う前に Pentaho と動作を照合してください。相対パスを保つため、取り込み先は入力ファイルと同じフォルダーにします。
