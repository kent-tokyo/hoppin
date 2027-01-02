import json, glob, avro.datafile, avro.io

for name in sorted(glob.glob("*.avro")):
    ids = []
    try:
        with open(name, "rb") as f:
            reader = avro.datafile.DataFileReader(f, avro.io.DatumReader())
            for row in reader:
                ids.append(row["id"])
        error = None
    except Exception as e:
        error = repr(e)
    print(json.dumps([name[:-5], ids, error]))
