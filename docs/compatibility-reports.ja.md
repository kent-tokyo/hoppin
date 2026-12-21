# 移行互換性レポート

このレポートは取り込み時の変換可否を集計する。実行結果の一致は別途検証する。詳細は [英語版](compatibility-reports.md) を参照。

## Hop の依存関係

```sh
hoppin hop analyze --json /path/to/hop-project > /tmp/hop-analysis.json
python3 scripts/hop_dependency_impact.py /tmp/hop-analysis.json \
  --output /tmp/hop-impact.json --markdown /tmp/hop-impact.md
```

解析済みのワークフロー参照をたどり、各未対応ファイルに依存する一意の親ファイル数を順位付けする。JSON には他の障害、注記、警告、分析対象外への参照を残す。循環する未対応ファイルは区別し、自分自身を親の件数に含めない。この件数は影響しうる範囲であり、修正後に移行可能になる件数ではない。未解決変数や分析対象外の子、複合障害、後から見つかる障害は、実際の移行を妨げる場合がある。修正後に全体を再解析して確認する。

## v0.8.9 の Hop 固定コーパス

Apache Hop の公開コーパス `f7b464dbf123de6832f79dc0e53a0673066c9d51` では、2,522 件中 1,008 件を取り込めました。v0.8.3 と v0.8.4 のどちらの基準と比べても、取り込み可能だった 82 件が Partial に変わりました。主な理由は Text File Input の型・書式や Text File Output の書式に未対応の設定があることです。該当する子パイプラインを呼ぶワークフローも含みます。

固定出力テストは 89 件中 80 件が一致し、9 件は実行できませんでした。実行できなかったうち 4 件は前回一致しており、今回は Text File Input の設定検査で止まりました。対象は UTF-8 BOM の検査 1 件と Select Values の検査 3 件です。移行前に `hoppin hop import --dry-run --json` で該当設定を確認してください。

## Pentaho の変換可否

```sh
python3 scripts/kettle_coverage_report.py --hoppin target/debug/hoppin \
  --corpus /path/to/pentaho-corpus --corpus-revision COMMIT_OR_SNAPSHOT \
  --hoppin-revision "$(git rev-parse HEAD)" --output /tmp/pentaho-coverage
```

存在しない出力ディレクトリを指定する。`report.json` はファイルごとの診断、`manifest.json` はパス・判定・SHA-256、`summary.json` と `summary.md` は集計。解析不能ファイルを全対象の分母に含め、解析済みファイルの比率も別に示す。対象となる全 KTR / KJB が診断結果に含まれることを確認する。リビジョンは入力した値をそのまま記録するため、実際の取得元と照合する。共有接続や子ファイルなどの不足は結果に影響する。取り込み成功率と出力一致率は異なる。
