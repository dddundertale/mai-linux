CC ?= gcc
MINGW_CC ?= x86_64-w64-mingw32-gcc

all: libserial_tiocm_shim.so com_timeout_fix.dll

libserial_tiocm_shim.so: serial_tiocm_shim.c
	$(CC) -shared -fPIC -O2 -Wall -Wextra -ldl -o $@ $<

com_timeout_fix.dll: com_timeout_fix.c
	$(MINGW_CC) -shared -O2 -Wall -Wextra -Wl,--image-base,0x190000000 -o $@ $< -lkernel32

clean:
	rm -f libserial_tiocm_shim.so com_timeout_fix.dll
