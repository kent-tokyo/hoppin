# Pentaho（Kettle）からの取り込み

[English](pentaho.md) | 日本語

Pentaho Data Integration からの移行の入り口です。`hoppin kettle analyze --json ./project` は `.ktr` と `.kjb` と子の参照を調べ、ファイルを書かずに試行変換の結果を報告します。試行変換できることは、動作が同じことを意味しません。

`hoppin kettle import file.ktr` は Apache Hop の取り込み機能を使って変換します。CSV・テキスト・Excel・JSON・XML ファイル、データベースの入出力・ルックアップ・更新、結合、計算、スクリプト、値の置き換え、並べ替え、集計、ピボット、振り分け、エラー処理などです（Pentaho ソースのサンプル 406 本中 148 本。[本物と比較した範囲](migration.ja.md#本物のツールと比較した範囲)を参照）。対応するものがない設定があると中止します。`hoppin kettle import file.kjb` は、対応するローカルの子ジョブと変換も取り込みます。未対応のステップや、いくつかの実行設定があると取り込みを停止し、既存の出力ファイルは上書きしません。

共有接続を使う場合は `kettle analyze` と `kettle import` に `--shared-objects /path/to/shared.xml` を指定します。URL の既定値が付くのは、素の絶対パスを持つ SQLite 接続だけで、ほかは実行時に URL を指定します。生成した定義には変換メモが残るので、使う前に Pentaho と動作を照合してください。相対パスを保つため、取り込み先は入力ファイルと同じフォルダーにします。
