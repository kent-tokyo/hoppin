# Hop Excel Input: sheet start position

Hoppin imports the selected Hop sheet's `startrow` and `startcol` as an open-ended Excel range. Hop uses zero-based offsets: row 3 and column 1 start at cell B4. When the header option is enabled, B4 is read as the header and data begins afterward; without a header, B4 is the first data row. Negative, invalid and out-of-range offsets stop the import rather than silently changing the starting position.

This improvement preserves the start position only. Hop's field metadata, number and date formats, limits and stopping at an empty row are not fully reproduced by the existing Excel importer. In particular, Hoppin may read rows after a blank row and use worksheet headers for column names. Verify columns and record counts against the original workbook when migrating.
