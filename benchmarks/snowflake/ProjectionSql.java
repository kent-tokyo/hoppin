import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.ResultSet;
import java.sql.Statement;
import java.util.Properties;

/** Runs one SQL statement for compare_projection.py using key-pair authentication. */
public class ProjectionSql {
    private static String required(String name) {
        String value = System.getenv(name);
        if (value == null || value.isBlank()) {
            throw new IllegalArgumentException(name + " is required");
        }
        return value;
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 1) {
            throw new IllegalArgumentException("expected one SQL statement");
        }
        Properties properties = new Properties();
        properties.setProperty("user", required("HOPPIN_SNOWFLAKE_USER"));
        properties.setProperty("private_key_file", required("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH"));
        properties.setProperty("authenticator", "SNOWFLAKE_JWT");
        String passphrase = System.getenv("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PASSPHRASE");
        if (passphrase != null && !passphrase.isEmpty()) {
            properties.setProperty("private_key_file_pwd", passphrase);
        }
        for (String key : new String[] {"ROLE", "WAREHOUSE", "DATABASE", "SCHEMA"}) {
            properties.setProperty(key.toLowerCase(), required("HOPPIN_SNOWFLAKE_" + key));
        }
        String account = required("HOPPIN_SNOWFLAKE_ACCOUNT");
        try (Connection connection = DriverManager.getConnection(
                "jdbc:snowflake://" + account + ".snowflakecomputing.com/", properties);
             Statement statement = connection.createStatement()) {
            if (statement.execute(args[0])) {
                try (ResultSet result = statement.getResultSet()) {
                    while (result.next()) {
                        for (int i = 1; i <= result.getMetaData().getColumnCount(); i++) {
                            if (i > 1) System.out.print('\t');
                            System.out.print(result.getString(i));
                        }
                        System.out.println();
                    }
                }
            }
        }
    }
}
