; one counter, one lamp: the smallest blink loop
.out led signal-L small-lamp
.var led = 0
.var t = 0
top:    jz t, toggle
        dec t
        jmp top
toggle: jz led, on
        dec led
        jmp wait
on:     inc led
wait:   inc t
        inc t
        inc t
        jmp top