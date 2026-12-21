# Apache Hop移行のPRと残件

2026-12-21時点の整理。PRはすべてドラフトで、番号順にすべてが同じブランチに含まれるわけではない。各PRの基点に対する競合判定だけで、`main` への統合や全変更の互換性が確認されたことにはならない。統合時は最新のPR状態とCIを再確認する。

## 未統合PR

- [#368](https://github.com/kent-tokyo/hoppin/pull/368): 共通の一括移行・CSV保護・予備処理。基点は `main`。
- [#369](https://github.com/kent-tokyo/hoppin/pull/369) → [#370](https://github.com/kent-tokyo/hoppin/pull/370) → [#383](https://github.com/kent-tokyo/hoppin/pull/383) → [#384](https://github.com/kent-tokyo/hoppin/pull/384): JavaScript文字列・行制御・レビュー済み年判定。#369は#368を基点とする。
- [#379](https://github.com/kent-tokyo/hoppin/pull/379) → [#380](https://github.com/kent-tokyo/hoppin/pull/380) → [#381](https://github.com/kent-tokyo/hoppin/pull/381) → [#382](https://github.com/kent-tokyo/hoppin/pull/382): テキスト入力・ファイル別件数・入力内容の照合。#379は#368を基点とする。
- [#385](https://github.com/kent-tokyo/hoppin/pull/385): #384を基点に#382の変更も取り込んだ統合。続いて [#386](https://github.com/kent-tokyo/hoppin/pull/386) → [#387](https://github.com/kent-tokyo/hoppin/pull/387) → [#388](https://github.com/kent-tokyo/hoppin/pull/388) → [#389](https://github.com/kent-tokyo/hoppin/pull/389) → [#390](https://github.com/kent-tokyo/hoppin/pull/390): 単独COPYとファイル別結果の保護、ワークフロー接続の検査、複数ファイル置換。このPRは#390を基点とする。
- [#372](https://github.com/kent-tokyo/hoppin/pull/372) → [#373](https://github.com/kent-tokyo/hoppin/pull/373) → [#374](https://github.com/kent-tokyo/hoppin/pull/374) → [#375](https://github.com/kent-tokyo/hoppin/pull/375) → [#376](https://github.com/kent-tokyo/hoppin/pull/376): CSV出力とJavaScriptの別系列。#372は#368を基点とし、上記#389の系列には含まれていない。
- [#377](https://github.com/kent-tokyo/hoppin/pull/377) → [#378](https://github.com/kent-tokyo/hoppin/pull/378): CSV比較と移行診断の別系列。#377は#368を基点とする。
- [#371](https://github.com/kent-tokyo/hoppin/pull/371): 保存済みのワークフロー・パイプライン実行記録の比較。#368を基点とする別系列。

このPRでは別系列を統合していない。相互に重なるファイルや仕様を検討し、競合を解消し、統合後の全体テストを行う必要がある。レビュー承認、CI結果、順序を確認するまでマージ済み・リリース済みと扱わない。

## 残っている主な作業

1. **更新単位の受入試験**: 複数ファイルの取込・正規化・置換を行う `snowflake-replace-staged` のモック試験に加え、専用Snowflake・S3・Windows環境で、2本目のCOPY失敗、0行、正規化失敗、件数不一致を別セッションから照合する。COMMIT結果不明時は自動再実行せず、照会して判断する。
2. **今回分の保証**: 実行IDの一意性と、公開済みS3キーを上書きしない運用を確認する。パスやヘッダー・件数だけでファイルの鮮度は証明できない。複数の独立SQLアクションや任意の既存スクリプトを、暗黙に一つのトランザクションへまとめない。
3. **Hop一括変換**: レビュー済みのSQL子呼出しを共通設定で複数ファイル更新へ置き換え、指定した通知経路の成功・失敗を扱う機能は追加した。元SQLとマニフェストの同等性は利用者が確認する。同一呼出しに対する予備処理との組合せ、対象範囲やトランザクション境界の自動解析は残る。
4. **JavaScriptと入力互換**: 実際の日時・年判定・文字列処理の8分類を網羅できるか検証し、同等性を判断できないものを報告する。Windows-31J、Excelの読取方式、値・列順・引用・NULLの新旧比較を行う。
5. **日次運用**: 共有フォルダーの未着・権限・切断、主と予備の切替、通知失敗後の終了状態をWindowsで確認する。外部スクリプトの引数と作業場所も実環境で照合する。
6. **照合と高速化**: 別系列のCSV・実行記録比較を統合する。接続再利用、日時、Excel、S3転送、定義再読込の効果を、結果と失敗時の状態が変わらないことを確認したうえで実測する。
7. **全件受入**: 利用者側のHPL 968本・HWF 107本で解析、共通設定を使った一括変換、実行経路・件数・値・終了コードの比較を行う。社内の定義とデータが未提供のため、現時点で全件対応とは判定できない。
