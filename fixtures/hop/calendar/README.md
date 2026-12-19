# Hop week-of-year reference

`WeekNumberProbe.java` uses Java's `GregorianCalendar`, the implementation used by Hop's `WEEK_OF_YEAR`. It emits 11,760 boundary-date cases covering all combinations of first weekday and minimum days, including leap-year and century boundaries. It fixes UTC and sets both week rules explicitly. Years are 1900 or later, so Java's historical Julian/Gregorian cutover is not tested.

To reproduce on a machine with a JDK:

```sh
mkdir -p /tmp/hoppin-week-probe
javac -d /tmp/hoppin-week-probe fixtures/hop/calendar/WeekNumberProbe.java
java -cp /tmp/hoppin-week-probe WeekNumberProbe > /tmp/hoppin-week-probe/week.csv
HOPPIN_WEEK_PROBE=/tmp/hoppin-week-probe/week.csv \
  cargo test -p hoppin-engine --lib hop_week_year_matches_jdk_probe -- --ignored
```
