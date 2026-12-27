"""Example trusted Python UDF. Hoppin passes a private input file path.

program = "/absolute/path/to/python3"
arguments = ["-I", "/absolute/path/to/normalize.py", "{input}"]
columns = ["name"]
outputs = { normalized = "string" }
"""
import json
import sys
import unicodedata

with open(sys.argv[1], encoding="utf-8") as source:
    batch = json.load(source)
assert batch["protocol"] == "hoppin-udf-v1"
json.dump({"rows": [[None if row[0] is None else unicodedata.normalize("NFKC", row[0]).strip()]
                    for row in batch["rows"]]}, sys.stdout, ensure_ascii=False)
