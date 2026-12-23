# Must be built with the headers and compiler of the running Hyprland: a plugin shares its C++ ABI.
CXX = g++
CXXFLAGS = -std=c++26 -O2 -g -Wall -Wno-pedantic -fPIC --no-gnu-unique $(shell pkg-config --cflags hyprland hyprgraphics pixman-1 libdrm pangocairo fontconfig)
SHADERS = $(wildcard ../../prototype/glass_gpu/*.frag ../../prototype/glass_gpu/*.vert)

all: build/liquidnix.so build/liquidnix-menus.so

build/liquidnix.so: $(patsubst %.cpp,build/%.o,$(wildcard *.cpp))
	$(CXX) -shared -o $@.new $^ -lGLESv2 $(shell pkg-config --libs hyprgraphics pangocairo fontconfig) && mv $@.new $@  # a running Hyprland keeps the file it has loaded

build/%.o: %.cpp $(wildcard *.hpp) $(SHADERS)
	@mkdir -p build
	$(CXX) $(CXXFLAGS) -c -o $@ $<

# In C, and only with libwayland: it is loaded once and stays (menus/menus.h)
build/liquidnix-menus.so: menus/menus.c menus/menus.h menus/menus.xml
	@mkdir -p build
	wayland-scanner server-header menus/menus.xml build/menus-server.h
	wayland-scanner private-code menus/menus.xml build/menus-protocol.c
	$(CC) -O2 -g -Wall -fPIC -shared -Ibuild -o $@.new menus/menus.c build/menus-protocol.c $(shell pkg-config --cflags --libs wayland-server) && mv $@.new $@

clean:
	rm -rf build
.PHONY: all clean
