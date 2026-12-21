# atomic 増分の Lookback

`db-input` に `incremental = "updated_at"` と `lookback = "2h"` を設定し、
出力を `mode = "upsert"` にして `hoppin run --atomic-incremental JOB` を実行します。
既存の atomic upsert ジョブでも、他の設定を変えずに Lookback だけを追加できます。

実行開始時に前回位置と今回の上限を出力 DB に保存し、各ページの出力と位置を
同じトランザクションで確定します。途中で停止した場合は同じ窓を再開します。
すでに読み終えた位置より前に遅れて届いた行は、次回の窓に含まれる場合に取得します。
窓より古い遅着・訂正には別途照合が必要で、物理削除は伝播しません。

現在は、入力と出力で同じ主キーを使い、変換でキーを変更しない構成に対応します。
整数キーのほか、文字列キーは出力の主キー索引が別の文字列を同一視しない場合に使えます。
SQLite は BINARY、PostgreSQL は deterministic、MySQL は utf8mb4 の binary かつ
NO PAD の照合順序が必要です。MySQL のキーは VARCHAR の全列索引に限ります。
出力は全非キー列を更新する upsert にしてください。値が変わらない行には UPDATE を
発行せず、NULL と文字の大小の違いも判定します。増分列は PostgreSQL の
タイムゾーンなし timestamp、MySQL の datetime、または SQLite の TEXT に保存した
`YYYY-MM-DD HH:MM:SS[.小数秒]` です。SQLite は順序が正しいことを確認するため
毎回すべての日時を検査します。出力先の日時列で小数秒が失われる場合や、値が
文字列列の長さを超える場合は、そのページを確定せず停止します。タイムゾーン依存の
出力日時列も拒否します。二次ユニークキーと MySQL timestamp は
現在の atomic Lookback では使えません。NULL カーソルや不適合な設定は拒否します。
同じ出力行を変更する別々のジョブは同時に実行しないでください。台帳が競合を検出するのは
同じジョブ名の実行同士です。

入力データが走査中に変わった場合、すべての中間変更を記録する機能ではありません。
出力 DB と `hoppin_recovery_commits` を一緒にバックアップし、復元時も両方を揃えてください。
