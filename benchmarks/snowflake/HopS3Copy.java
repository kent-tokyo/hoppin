import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.Statement;
import java.util.Properties;

/** Load one isolated Hop S3 output folder into a dedicated staging table. */
public final class HopS3Copy {
    private static String required(String name) {
        String value = System.getenv(name);
        if (value == null || value.isEmpty()) throw new IllegalArgumentException("Missing " + name);
        return value;
    }

    private static String identity(String name) {
        if (!name.matches("[A-Za-z_][A-Za-z0-9_]*(\\.[A-Za-z_][A-Za-z0-9_]*){0,2}"))
            throw new IllegalArgumentException("Invalid table identifier");
        String[] parts = name.toUpperCase(java.util.Locale.ROOT).split("\\.");
        String database = required("HOPPIN_SNOWFLAKE_DATABASE").toUpperCase(java.util.Locale.ROOT);
        String schema = required("HOPPIN_SNOWFLAKE_SCHEMA").toUpperCase(java.util.Locale.ROOT);
        if (!database.matches("[A-Z_][A-Z0-9_]*") || !schema.matches("[A-Z_][A-Z0-9_]*"))
            throw new IllegalArgumentException("Invalid session identifier");
        if (parts.length == 3) return String.join(".", parts);
        if (parts.length == 2) return database + "." + String.join(".", parts);
        return database + "." + schema + "." + parts[0];
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 1 || !args[0].matches("[A-Za-z_][A-Za-z0-9_]*(\\.[A-Za-z_][A-Za-z0-9_]*){0,2}"))
            throw new IllegalArgumentException("Expected a staging table identifier");
        String target = required("BENCH_TARGET_TABLE");
        String history = required("BENCH_HISTORY_TABLE");
        String stagingIdentity = identity(args[0]);
        String targetIdentity = identity(target);
        String historyIdentity = identity(history);
        if (stagingIdentity.equals(targetIdentity) || stagingIdentity.equals(historyIdentity)
                || targetIdentity.equals(historyIdentity))
            throw new IllegalArgumentException("Staging, target and history tables must be distinct");
        String stage = required("BENCH_S3_STAGE");
        if (!stage.matches("@[A-Za-z_][A-Za-z0-9_]*(\\.[A-Za-z_][A-Za-z0-9_]*){0,2}"))
            throw new IllegalArgumentException("Invalid external stage identifier");
        String prefix = required("BENCH_S3_RUN_ID");
        if (!prefix.matches("[0-9a-fA-F-]{36}")) throw new IllegalArgumentException("Invalid run ID");
        String account = required("HOPPIN_SNOWFLAKE_ACCOUNT");
        if (!account.matches("[A-Za-z0-9-]+")) throw new IllegalArgumentException("Invalid account");
        Properties properties = new Properties();
        for (String key : new String[] {"USER", "ROLE", "WAREHOUSE", "DATABASE", "SCHEMA"})
            properties.put(key.toLowerCase(), required("HOPPIN_SNOWFLAKE_" + key));
        properties.put("private_key_file", required("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH"));
        properties.put("authenticator", "SNOWFLAKE_JWT");
        try (Connection connection = DriverManager.getConnection(
                "jdbc:snowflake://" + account + ".snowflakecomputing.com/", properties);
             Statement statement = connection.createStatement()) {
            statement.execute("TRUNCATE TABLE " + args[0]);
            statement.execute("COPY INTO " + args[0] + " FROM " + stage + "/hop-benchmark-" + prefix + "/ "
                    + "PATTERN='.*[.]csv[.]gz' "
                    + "FILE_FORMAT=(TYPE=CSV FIELD_OPTIONALLY_ENCLOSED_BY='\"' "
                    + "ESCAPE=NONE ESCAPE_UNENCLOSED_FIELD=NONE EMPTY_FIELD_AS_NULL=TRUE NULL_IF=('NULL','null','\\\\N') "
                    + "TRIM_SPACE=FALSE ERROR_ON_COLUMN_COUNT_MISMATCH=TRUE COMPRESSION=GZIP ENCODING='UTF8') "
                    + "ON_ERROR=ABORT_STATEMENT");
        }
    }
}
