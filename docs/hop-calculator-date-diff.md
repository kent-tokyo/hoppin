# Hop Calculator: date differences

Hop Calculator's `DATE_DIFF`, `DATE_DIFF_HR`, `DATE_DIFF_MN`, `DATE_DIFF_SEC` and `DATE_DIFF_MSEC` calculate the difference A minus B in days, hours, minutes, seconds and milliseconds. Hoppin imports them as `hop_date_diff(A, B, unit)`. Inputs are reduced to millisecond precision before subtraction; whole units are truncated toward zero. A difference of less than one day therefore produces zero days even across midnight.

Hoppin timestamps have no time zone. The imported calculation compares local wall-clock values and rejects dates before 1582-10-15 rather than assuming the same historical calendar as Hop. Hop runs with a Java time zone and can resolve ambiguous or nonexistent daylight-saving times differently; verify time-zone conversions and source values when migrating. NULL input produces NULL. Existing imported `DATE_DIFF` definitions should be regenerated to use the corrected time-aware calculation.
