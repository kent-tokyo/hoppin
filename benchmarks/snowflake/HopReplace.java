import java.math.BigDecimal;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.sql.PreparedStatement;
import java.util.HexFormat;
import java.util.UUID;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.ResultSet;
import java.sql.Statement;
import java.util.Properties;

/** Apply and validate the output of the Hop staging pipeline. */
public final class HopReplace {
    private static String required(String name) {
        String value = System.getenv(name);
        if (value == null || value.isEmpty()) throw new IllegalArgumentException("Missing " + name);
        return value;
    }

    private static String table(String value) {
        if (!value.matches("[A-Za-z_][A-Za-z0-9_]*(\\.[A-Za-z_][A-Za-z0-9_]*){0,2}"))
            throw new IllegalArgumentException("Invalid table identifier");
        return value;
    }

    private static String identity(String name) {
        String[] parts = table(name).toUpperCase(java.util.Locale.ROOT).split("\\.");
        String database = required("HOPPIN_SNOWFLAKE_DATABASE").toUpperCase(java.util.Locale.ROOT);
        String schema = required("HOPPIN_SNOWFLAKE_SCHEMA").toUpperCase(java.util.Locale.ROOT);
        if (!database.matches("[A-Z_][A-Z0-9_]*") || !schema.matches("[A-Z_][A-Z0-9_]*"))
            throw new IllegalArgumentException("Invalid session identifier");
        if (parts.length == 3) return String.join(".", parts);
        if (parts.length == 2) return database + "." + String.join(".", parts);
        return database + "." + schema + "." + parts[0];
    }

    private static String hashFile(String path) throws Exception {
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        try (InputStream input = Files.newInputStream(Path.of(path))) {
            byte[] buffer = new byte[1024 * 1024];
            int count;
            while ((count = input.read(buffer)) != -1) digest.update(buffer, 0, count);
        }
        return "sha256:" + HexFormat.of().formatHex(digest.digest());
    }

    private static void verify(Statement statement, String table, String period,
                               long expectedRows, BigDecimal expectedSum) throws Exception {
        String sql = "SELECT COUNT(*), COALESCE(SUM(AMOUNT), 0), "
                + "COUNT_IF(PERIOD IS NULL OR PERIOD <> '" + period + "') FROM " + table;
        try (ResultSet rows = statement.executeQuery(sql)) {
            if (!rows.next() || rows.getLong(1) != expectedRows
                    || rows.getBigDecimal(2).compareTo(expectedSum) != 0 || rows.getLong(3) != 0)
                throw new IllegalStateException("Staging data failed validation");
        }
    }

    public static void main(String[] args) throws Exception {
        boolean verifyFull = args.length == 5 && args[0].equals("--verify-full");
        boolean verifyOnly = args.length == 5 && (args[0].equals("--verify") || verifyFull);
        if (args.length != 4 && !verifyOnly)
            throw new IllegalArgumentException("Expected [--verify|--verify-full] stage, target, rows, sum");
        int offset = verifyOnly ? 1 : 0;
        String stage = table(args[offset]);
        String target = table(args[offset + 1]);
        if (identity(stage).equals(identity(target))) throw new IllegalArgumentException("Stage and target must differ");
        String period = required("BENCH_PERIOD");
        if (!period.matches("[0-9]{6}")) throw new IllegalArgumentException("Invalid period");
        long expectedRows = Long.parseLong(args[offset + 2]);
        if (expectedRows < 0) throw new IllegalArgumentException("Invalid row count");
        BigDecimal expectedSum = new BigDecimal(args[offset + 3]);
        Properties properties = new Properties();
        properties.put("user", required("HOPPIN_SNOWFLAKE_USER"));
        properties.put("private_key_file", required("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH"));
        properties.put("authenticator", "SNOWFLAKE_JWT");
        properties.put("db", required("HOPPIN_SNOWFLAKE_DATABASE"));
        properties.put("schema", required("HOPPIN_SNOWFLAKE_SCHEMA"));
        properties.put("warehouse", required("HOPPIN_SNOWFLAKE_WAREHOUSE"));
        properties.put("role", required("HOPPIN_SNOWFLAKE_ROLE"));
        String account = required("HOPPIN_SNOWFLAKE_ACCOUNT");
        if (!account.matches("[A-Za-z0-9-]+")) throw new IllegalArgumentException("Invalid account");
        try (Connection connection = DriverManager.getConnection(
                "jdbc:snowflake://" + account + ".snowflakecomputing.com/", properties);
             Statement statement = connection.createStatement()) {
            if (verifyOnly) {
                try (ResultSet result = statement.executeQuery("SELECT COUNT(*), COALESCE(SUM(AMOUNT),0) FROM "
                        + target + " WHERE PERIOD = '" + period + "'")) {
                    if (!result.next() || result.getLong(1) != expectedRows
                            || result.getBigDecimal(2).compareTo(expectedSum) != 0)
                        throw new IllegalStateException("Target data failed validation");
                }
                if (verifyFull) {
                    String left = "SELECT PERIOD, DESCRIPTION, AMOUNT, COUNT(*) N FROM " + stage
                            + " GROUP BY PERIOD, DESCRIPTION, AMOUNT";
                    String right = "SELECT PERIOD, DESCRIPTION, AMOUNT, COUNT(*) N FROM " + target
                            + " WHERE PERIOD = '" + period + "' GROUP BY PERIOD, DESCRIPTION, AMOUNT";
                    String sql = "SELECT COUNT(*) FROM (" + left + ") a FULL OUTER JOIN (" + right + ") b ON "
                            + "EQUAL_NULL(a.PERIOD,b.PERIOD) AND EQUAL_NULL(a.DESCRIPTION,b.DESCRIPTION) "
                            + "AND EQUAL_NULL(a.AMOUNT,b.AMOUNT) WHERE COALESCE(a.N,0) <> COALESCE(b.N,0)";
                    try (ResultSet mismatches = statement.executeQuery(sql)) {
                        if (!mismatches.next() || mismatches.getLong(1) != 0)
                            throw new IllegalStateException("Target rows differ from staging rows");
                    }
                }
                return;
            }
            String history = table(required("BENCH_HISTORY_TABLE"));
            if (identity(history).equals(identity(stage)) || identity(history).equals(identity(target)))
                throw new IllegalArgumentException("History table must be separate");
            String inputPath = required("BENCH_INPUT");
            String inputHash = hashFile(inputPath);
            statement.execute("CREATE TABLE IF NOT EXISTS " + history
                    + " (LOAD_ID VARCHAR, TARGET_TABLE VARCHAR, PERIOD VARCHAR, SOURCE_FILE VARCHAR, "
                    + "SOURCE_HASH VARCHAR, ROW_COUNT NUMBER, LOADED_AT TIMESTAMP_TZ DEFAULT CURRENT_TIMESTAMP())");
            verify(statement, stage, period, expectedRows, expectedSum);
            connection.setAutoCommit(false);
            try {
                statement.executeUpdate("DELETE FROM " + target + " WHERE PERIOD = '" + period + "'");
                statement.executeUpdate("INSERT INTO " + target
                        + " (PERIOD, DESCRIPTION, AMOUNT) SELECT PERIOD, DESCRIPTION, AMOUNT FROM " + stage);
                try (ResultSet result = statement.executeQuery("SELECT COUNT(*), COALESCE(SUM(AMOUNT),0) FROM "
                        + target + " WHERE PERIOD = '" + period + "'")) {
                    if (!result.next() || result.getLong(1) != expectedRows
                            || result.getBigDecimal(2).compareTo(expectedSum) != 0)
                        throw new IllegalStateException("Target data failed validation");
                }
                try (PreparedStatement record = connection.prepareStatement("INSERT INTO " + history
                        + " (LOAD_ID, TARGET_TABLE, PERIOD, SOURCE_FILE, SOURCE_HASH, ROW_COUNT) VALUES (?, ?, ?, ?, ?, ?)")) {
                    record.setString(1, UUID.randomUUID().toString());
                    record.setString(2, target);
                    record.setString(3, period);
                    record.setString(4, inputPath);
                    record.setString(5, inputHash);
                    record.setLong(6, expectedRows);
                    record.executeUpdate();
                }
                connection.commit();
            } catch (Exception error) {
                connection.rollback();
                throw error;
            }
        }
    }
}
