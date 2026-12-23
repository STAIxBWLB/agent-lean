Running python3 main.py report with two lines on standard input prints 1
when the last line has no trailing newline. It should print 2, just as it
does with a final newline. Empty input counts as zero lines. In UTF-8 input
only LF ends a line. A lone carriage return, form feed or Unicode line
separator is ordinary content.
