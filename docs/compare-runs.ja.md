# 保存した実行記録の比較

[English](compare-runs.md)

`hoppin compare-runs` は、保存済みの `hoppin run --json` の記録を読み、パイプラインやワークフローを再実行せずに比較する。SQL、通知、外部コマンド、S3への書込みも実行しない。

WindowsのPowerShellで、実際の終了コードと記録を一緒に保存する例：

```powershell
$json = hoppin run --json .\workflow.toml | Out-String
$code = $LASTEXITCODE
$record = @{ exit_code = $code; report = ($json | ConvertFrom-Json) }
$record | ConvertTo-Json -Depth 100 | Set-Content -Encoding UTF8 .\run-before.json
# 別の実行でrun-after.jsonを同じ形で採取する
hoppin compare-runs --json .\run-before.json .\run-after.json
```

UTF-8 BOM付きファイルも読める。終了コードは0が比較可能な項目の一致、2が差異、3が記録不足、1が入力・読込エラー。差異と記録不足が両方あれば2を返し、JSONの両方の配列に記載する。`--` の後ろでは `-` で始まるファイル名を指定できる。

ワークフローでは実行されたアクションの順序、名前、種類、ネスト深さ、成功・未着・データエラー、同じアクションの実行回数、子パイプラインの読込・出力・除外・不良件数を照合する。パイプラインでは4種の全体件数に加え、各ステップの順序と入出力・除外・不良・分岐件数を比較する。両方の実際の終了コード、実行ステータスも照合する。アクション名を含む実際の値、メッセージ、通知先、実行ID、実行時間は出力せず、差異を `actions[0].name` のような位置で示す。

終了コードの外枠なしでも `run --json` の出力を読めるが、実際のプロセス終了コードは確認できないため、一致と断定せず終了コード3にする。必要なフィールドや子処理件数が欠けた場合も `unavailable` に示す。実行途中の失敗などで `kind` やステップ情報を含まないエラーJSONは、対応する比較が記録不足になる。データ内容・列順やNULL値はこのコマンドでは照合しないので、出力ファイルを `compare-csv` でも比較する。

Apache Hopのログを直接解釈する機能はまだない。Hop側の記録を比較する場合は、上記のHoppinのJSON形式に正確に対応付けた記録が別途必要であり、取得できなかった項目を推測で埋めてはいけない。並列実行でアクションの順序が変わった場合も順序の差として報告する。

外枠とワークフロー記録の最小例：

```json
{
  "exit_code": 0,
  "report": {
    "kind": "workflow",
    "ok": true,
    "status": "success",
    "actions": [{
      "name": "load", "type": "pipeline", "depth": 0,
      "ok": true, "missing": false, "data_failure": false,
      "counts": {"read": 100, "output_rows": 99, "excluded": 1, "rejected": 0}
    }]
  }
}
```

`counts` が取得できない子処理を0件として記録すると、取込漏れを隠すおそれがある。取得できない場合は省略または `null` のままにし、`unavailable` を確認する。
