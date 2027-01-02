import java.io.File;
import org.apache.avro.file.DataFileReader;
import org.apache.avro.generic.GenericDatumReader;
import org.apache.avro.generic.GenericRecord;

class ReadAvro {
    public static void main(String[] files) throws Exception {
        for (String file : files) {
            try (DataFileReader<GenericRecord> rows =
                     new DataFileReader<>(new File(file), new GenericDatumReader<>())) {
                System.out.print(file);
                while (rows.hasNext()) System.out.print(" " + rows.next().get("id"));
                System.out.println();
            }
        }
    }
}
