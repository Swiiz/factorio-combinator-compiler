# Error hints

Each `##` heading is a case-insensitive regular expression matched against the error message. The first match wins.

## signal budget
Raise the Signal budget in Settings, or set it to 0 for no limit.

## recurs
Combinators have no call stack. Use a loop instead.

## float|double
Circuit signals are whole numbers. Scale up (for example, work in hundredths).

## undeclared|unknown (var|ident)
Declare it first, like: int name;

## too many signals
Turn on Quality signals, switch Compile mode to Multi-combinator, or shrink the program.

## no #screen
Declare the screen first, like: #screen scr 4 4 rgb

## no #display
Declare the display first, like: #display score 3

## only 0 or 1
in(name) only says whether a port is on. Compare the port name itself inside tick { }.

## unknown port
Declare the input first, like: #in level signal-T

## device must be
Use one of the listed entity names after the signal, or "wire", or nothing.

## signal
Use in-game signal names such as signal-A or iron-plate, or raise the lane count in Settings.

## expected
Check this line and the one above for a missing ; ) or }.
