/*
 * Load an After Effects plugin through the aexlo C API, list its parameters,
 * render one frame and save it as a PPM image.
 *
 *     render <plugin> <out.ppm>
 *
 * C++17. Build (after `cargo build -p aexlo-capi`, from the repository root):
 * Windows
 *     clang++ -std=c++17 crates/aexlo-capi/examples/render.cpp \
 *       -I crates/aexlo-capi/include -L target/debug -laexlo_capi.dll \
 *       -o render.exe
 *     cp target/debug/aexlo_capi.dll .
 * macOS
 *     clang++ -std=c++17 crates/aexlo-capi/examples/render.cpp \
 *       -I crates/aexlo-capi/include -L target/debug -laexlo_capi -o render
 *     DYLD_LIBRARY_PATH=target/debug ./render \
 *       fixtures/plugins/macos/FillColor.plugin out.ppm
 */

#define _CRT_SECURE_NO_WARNINGS /* fopen on MSVC */
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>

#include "aexlo.h"

#define WIDTH 320
#define HEIGHT 180

/* Print the message of the call that just failed. */
static void report(const char *what) {
  /* A message longer than the buffer comes back cut short, still NUL-terminated. */
  char message[512] = "";
  aexlo_last_error(message, sizeof message, nullptr);
  std::fprintf(stderr, "%s: %s\n", what, message);
}

static void list_params(AexloInstance *fx) {
  std::size_t count = 0;
  if (aexlo_param_count(fx, &count) != AEXLO_OK) {
    report("param_count");
    return;
  }
  for (std::size_t i = 1; i < count; i++) {
    char name[256];
    /* A name longer than the buffer comes back cut short, which is enough here. */
    AexloStatus status = aexlo_param_name(fx, i, name, sizeof name, nullptr);
    if (status != AEXLO_OK && status != AEXLO_ERR_BUFFER_TOO_SMALL) {
      report("param_name");
      continue;
    }

    AexloParamInfo info = {};
    info.struct_size = sizeof info;
    if (aexlo_param_info(fx, i, &info) != AEXLO_OK) {
      report("param_info");
      continue;
    }

    std::printf("%2zu %-24s kind %2d", i, name, static_cast<int>(info.kind));
    AexloParamValue value = {};
    /* Layers, groups and buttons have no value, so a failure is expected. */
    if (aexlo_get_param(fx, i, &value) == AEXLO_OK) {
      switch (value.kind) {
        case AEXLO_PARAM_FLOAT_SLIDER: std::printf("  = %g", value.v.f); break;
        case AEXLO_PARAM_FIXED_SLIDER: std::printf("  = %g", value.v.fixed); break;
        case AEXLO_PARAM_SLIDER: std::printf("  = %d", static_cast<int>(value.v.slider)); break;
        case AEXLO_PARAM_ANGLE: std::printf("  = %g deg", value.v.angle); break;
        case AEXLO_PARAM_POINT:
          std::printf("  = (%g, %g)", value.v.point.x, value.v.point.y);
          break;
        case AEXLO_PARAM_CHECKBOX: std::printf("  = %s", value.v.checkbox ? "on" : "off"); break;
        case AEXLO_PARAM_POPUP: std::printf("  = choice %d", static_cast<int>(value.v.popup)); break;
        case AEXLO_PARAM_COLOR:
          std::printf("  = rgba(%u, %u, %u, %u)", value.v.color.r, value.v.color.g,
                      value.v.color.b, value.v.color.a);
          break;
        default: break;
      }
    }
    std::printf("\n");
  }
}

int main(int argc, char **argv) {
  if (argc != 3) {
    std::fprintf(stderr, "usage: %s <plugin> <out.ppm>\n", argv[0]);
    return 2;
  }
  if (aexlo_abi_version() != AEXLO_ABI_VERSION) {
    std::fprintf(stderr, "header and library versions differ\n");
    return 1;
  }

  AexloLoadOptions opts = {};
  opts.struct_size = sizeof opts;
  opts.width = WIDTH;
  opts.height = HEIGHT;

  AexloInstance *fx = nullptr;
  if (aexlo_load(argv[1], &opts, &fx) != AEXLO_OK) {
    report("load");
    return 1;
  }

  /* From here on, every exit goes through `done`, which frees what was made. */
  int result = 1;
  unsigned char *rgba = nullptr;
  std::uint32_t width = 0, height = 0;
  AexloImage dst = {};
  std::FILE *out = nullptr;
  bool written = false;

  list_params(fx);

  AexloTime time = {0, 1, 30};
  if (aexlo_set_time(fx, time) != AEXLO_OK) {
    report("set_time");
    goto done;
  }
  if (aexlo_render(fx, AEXLO_RENDER_AUTO) != AEXLO_OK) {
    report("render");
    goto done;
  }

  if (aexlo_output_info(fx, &width, &height, nullptr) != AEXLO_OK) {
    report("output_info");
    goto done;
  }
  rgba = static_cast<unsigned char *>(std::malloc(static_cast<std::size_t>(width) * height * 4));
  if (!rgba) {
    std::fprintf(stderr, "out of memory for a %ux%u frame\n", static_cast<unsigned>(width),
                 static_cast<unsigned>(height));
    goto done;
  }
  dst = AexloImage{width, height, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, rgba};
  if (aexlo_read_output(fx, &dst) != AEXLO_OK) {
    report("read_output");
    goto done;
  }

  out = std::fopen(argv[2], "wb");
  if (!out) {
    std::perror(argv[2]);
    goto done;
  }
  written = std::fprintf(out, "P6\n%u %u\n255\n", static_cast<unsigned>(width),
                         static_cast<unsigned>(height)) > 0;
  for (std::size_t i = 0; written && i < static_cast<std::size_t>(width) * height; i++) {
    written = std::fwrite(rgba + i * 4, 1, 3, out) == 3;
  }
  /* fclose flushes the buffer, so a full disk may show only there. */
  if (std::fclose(out) != 0 || !written) {
    std::perror(argv[2]);
    goto done;
  }
  std::printf("wrote %ux%u to %s\n", static_cast<unsigned>(width), static_cast<unsigned>(height),
              argv[2]);
  result = 0;

done:
  std::free(rgba);
  /* Runs the plugin's setdown and unloads it, even after a failed render. */
  if (aexlo_free(fx) != AEXLO_OK) {
    report("free");
    result = 1;
  }
  return result;
}
