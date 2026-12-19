// Emit GregorianCalendar week numbers for reproducible comparison with Hop.
// Weekday arguments use ISO numbering (Monday=1, Sunday=7).
import java.time.LocalDate;
import java.util.Calendar;
import java.util.GregorianCalendar;
import java.util.Locale;
import java.util.TimeZone;

public class WeekNumberProbe {
  public static void main(String[] args) {
    int[] years = {1900, 1999, 2000, 2001, 2004, 2015, 2016, 2019, 2020, 2021, 2022, 2024, 2026, 2099, 2100};
    for (int year : years) {
      for (int first = 1; first <= 7; first++) {
        for (int minimum = 1; minimum <= 7; minimum++) {
          for (int i = 0; i < 16; i++) {
            LocalDate date = i < 8 ? LocalDate.of(year, 1, 1).plusDays(i)
                                   : LocalDate.of(year, 12, 24).plusDays(i - 8);
            Calendar calendar = new GregorianCalendar(TimeZone.getTimeZone("UTC"), Locale.ROOT);
            calendar.clear();
            calendar.setFirstDayOfWeek(first == 7 ? Calendar.SUNDAY : first + 1);
            calendar.setMinimalDaysInFirstWeek(minimum);
            calendar.set(date.getYear(), date.getMonthValue() - 1, date.getDayOfMonth(), 12, 0, 0);
            System.out.printf("%s,%d,%d,%d%n", date, first, minimum, calendar.get(Calendar.WEEK_OF_YEAR));
          }
        }
      }
    }
  }
}
