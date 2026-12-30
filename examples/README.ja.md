# サンプル

[English](README.md) | 日本語

入力ファイルと期待する結果が付いた、小さなプロジェクトです。すべてテストで実行しています。

| サンプル | 内容 | 必要なもの |
| --- | --- | --- |
| [Excel から MySQL](excel-to-mysql/README.ja.md) | 月次の Excel を検査し、不正な行を分けて、残りを upsert する。AI クライアントから使う例も | MySQL か MariaDB |
| [Apache Hop からの移行](hop-migration/README.ja.md) | `.hpl` を分析、取り込み、実行して CSV を比べる | なし |
| [データ品質の検査](data-quality/README.ja.md) | ルール検査、理由つきの不合格行、重複した ID | なし |

`cargo install hoppin --locked` か[リリース](https://github.com/kent-tokyo/hoppin/releases/latest)から `hoppin` を入れ、フォルダーをコピーして、各 README のコマンドを実行します。
