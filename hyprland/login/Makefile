build/liquidnix-hold: hold.c
	@mkdir -p build
	$(CC) -std=c11 -O2 -Wall -Wextra -Werror $(CFLAGS) $< -o $@ $$(pkg-config --cflags --libs libdrm)
