/*
 * Read a PPM image, feed it to an After Effects plugin as its input layer,
 * and save what the plugin renders as another PPM.
 *
 *     apply <plugin> <in.ppm> <out.ppm>
 *
 * `in.ppm` is a binary PPM (P6, maxval 255, comments allowed). The image is
 * handed over at 8 bpc, which every plugin supports; `aexlo_read_output`
 * converts the rendered frame to the RGBA8 the PPM needs, whatever depth the
 * plugin produced.
 *
 * C++17. Build it like render.cpp in this directory; on macOS:
 *     clang++ -std=c++17 crates/aexlo-capi/examples/apply.cpp \
 *       -I crates/aexlo-capi/include -L target/debug -laexlo_capi -o apply
 *     DYLD_LIBRARY_PATH=target/debug ./apply \
 *       fixtures/plugins/macos/AOD_ColorChange.plugin in.ppm out.ppm
 */

#define _CRT_SECURE_NO_WARNINGS /* fopen on MSVC */
#include <cctype>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>

#include "aexlo.h"

/* Print the message of the call that just failed. */
static void report(const char *what) {
  /* A message longer than the buffer comes back cut short, still NUL-terminated. */
  char message[512] = "";
  aexlo_last_error(message, sizeof message, nullptr);
  std::fprintf(stderr, "%s: %s\n", what, message);
}

/* Read the next PPM header token, skipping whitespace and `#` comments. */
static int header_token(std::FILE *in, char *token, std::size_t cap) {
  int c;
  do {
    c = std::fgetc(in);
    if (c == '#') {
      while (c != '\n' && c != EOF) c = std::fgetc(in);
    }
  } while (c != EOF && (c == '#' || std::isspace(static_cast<unsigned char>(c))));
  if (c == EOF) return -1;

  std::size_t n = 0;
  while (c != EOF && !std::isspace(static_cast<unsigned char>(c))) {
    if (n + 1 < cap) token[n++] = static_cast<char>(c);
    c = std::fgetc(in);
  }
  token[n] = '\0';
  return 0;
}

static int parse_number(const char *token, unsigned long *out) {
  if (!std::isdigit(static_cast<unsigned char>(token[0]))) return -1;
  char *end = nullptr;
  unsigned long value = std::strtoul(token, &end, 10);
  if (*end != '\0' || value > AEXLO_MAX_SIZE) return -1;
  *out = value;
  return 0;
}

/* Read a P6 PPM into row-packed RGBA8 with an opaque alpha channel. */
static int read_ppm(const char *path, std::uint32_t *width, std::uint32_t *height,
                    unsigned char **rgba) {
  std::FILE *in = std::fopen(path, "rb");
  if (!in) {
    std::perror(path);
    return -1;
  }

  char token[32];
  unsigned long w = 0, h = 0, max = 0;
  int header = header_token(in, token, sizeof token) == 0 && std::strcmp(token, "P6") == 0 &&
               header_token(in, token, sizeof token) == 0 && parse_number(token, &w) == 0 &&
               header_token(in, token, sizeof token) == 0 && parse_number(token, &h) == 0 &&
               header_token(in, token, sizeof token) == 0 && parse_number(token, &max) == 0;
  if (!header || w == 0 || h == 0 || max != 255) {
    std::fprintf(stderr, "%s: expected a P6 PPM with maxval 255, up to %d by %d\n", path,
                 AEXLO_MAX_SIZE, AEXLO_MAX_SIZE);
    std::fclose(in);
    return -1;
  }

  std::size_t pixels = static_cast<std::size_t>(w) * h;
  unsigned char *rgb = static_cast<unsigned char *>(std::malloc(pixels * 3));
  unsigned char *out = static_cast<unsigned char *>(std::malloc(pixels * 4));
  if (!rgb || !out) {
    std::fprintf(stderr, "out of memory for a %lu by %lu image\n", w, h);
    std::free(rgb);
    std::free(out);
    std::fclose(in);
    return -1;
  }
  if (std::fread(rgb, 3, pixels, in) != pixels) {
    std::fprintf(stderr, "%s: the pixel data ends early\n", path);
    std::free(rgb);
    std::free(out);
    std::fclose(in);
    return -1;
  }
  std::fclose(in);

  for (std::size_t i = 0; i < pixels; i++) {
    out[i * 4 + 0] = rgb[i * 3 + 0];
    out[i * 4 + 1] = rgb[i * 3 + 1];
    out[i * 4 + 2] = rgb[i * 3 + 2];
    out[i * 4 + 3] = 255;
  }
  std::free(rgb);

  *width = static_cast<std::uint32_t>(w);
  *height = static_cast<std::uint32_t>(h);
  *rgba = out;
  return 0;
}

static int write_ppm(const char *path, std::uint32_t width, std::uint32_t height,
                     const unsigned char *rgba) {
  std::FILE *out = std::fopen(path, "wb");
  if (!out) {
    std::perror(path);
    return -1;
  }
  /* PPM has no alpha, so drop every fourth byte. */
  bool written = std::fprintf(out, "P6\n%u %u\n255\n", static_cast<unsigned>(width),
                              static_cast<unsigned>(height)) > 0;
  for (std::size_t i = 0; written && i < static_cast<std::size_t>(width) * height; i++) {
    written = std::fwrite(rgba + i * 4, 1, 3, out) == 3;
  }
  /* fclose flushes the buffer, so a full disk may show only there. */
  if (std::fclose(out) != 0 || !written) {
    std::perror(path);
    return -1;
  }
  return 0;
}

int main(int argc, char **argv) {
  if (argc != 4) {
    std::fprintf(stderr, "usage: %s <plugin> <in.ppm> <out.ppm>\n", argv[0]);
    return 2;
  }
  if (aexlo_abi_version() != AEXLO_ABI_VERSION) {
    std::fprintf(stderr, "header and library versions differ\n");
    return 1;
  }

  std::uint32_t width = 0, height = 0;
  unsigned char *input_pixels = nullptr;
  if (read_ppm(argv[2], &width, &height, &input_pixels) != 0) return 1;

  /* Setup sees the image's size, so the plugin can size its input layer. */
  AexloLoadOptions opts = {};
  opts.struct_size = sizeof opts;
  opts.width = width;
  opts.height = height;

  AexloInstance *fx = nullptr;
  if (aexlo_load(argv[1], &opts, &fx) != AEXLO_OK) {
    report("load");
    std::free(input_pixels);
    return 1;
  }

  /* From here on, every exit goes through `done`, which frees what was made. */
  int result = 1;
  unsigned char *output_pixels = nullptr;
  AexloTime time = {0, 1, 30};
  AexloDepth depth = AEXLO_DEPTH_U8;
  AexloImage output = {};

  /* Ask for the length first, then for the text itself. */
  std::size_t about_len = 0;
  if (aexlo_about(fx, nullptr, 0, &about_len) == AEXLO_OK) {
    char *about = static_cast<char *>(std::malloc(about_len + 1));
    if (about) {
      if (aexlo_about(fx, about, about_len + 1, nullptr) == AEXLO_OK) std::printf("%s\n", about);
      std::free(about);
    }
  }

  /* Rows are packed, so `row_bytes` is 0; aexlo reads the pixels only during
     this call and copies them. */
  AexloImage input = {width, height, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, input_pixels};
  if (aexlo_set_input(fx, &input) != AEXLO_OK) {
    report("set_input");
    goto done;
  }
  /* The output size does not follow the input, so set it too. */
  if (aexlo_set_output_size(fx, width, height) != AEXLO_OK) {
    report("set_output_size");
    goto done;
  }

  if (aexlo_set_time(fx, time) != AEXLO_OK) {
    report("set_time");
    goto done;
  }
  if (aexlo_render(fx, AEXLO_RENDER_AUTO) != AEXLO_OK) {
    report("render");
    goto done;
  }

  if (aexlo_output_info(fx, &width, &height, &depth) != AEXLO_OK) {
    report("output_info");
    goto done;
  }
  output_pixels = static_cast<unsigned char *>(
      std::malloc(static_cast<std::size_t>(width) * height * 4));
  if (!output_pixels) {
    std::fprintf(stderr, "out of memory for a %ux%u frame\n", static_cast<unsigned>(width),
                 static_cast<unsigned>(height));
    goto done;
  }

  /* `read_output` converts the plugin's depth and channel order to this. */
  output = AexloImage{width, height, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, output_pixels};
  if (aexlo_read_output(fx, &output) != AEXLO_OK) {
    report("read_output");
    goto done;
  }
  if (write_ppm(argv[3], width, height, output_pixels) != 0) goto done;

  std::printf("rendered %ux%u at %d bpc to %s\n", static_cast<unsigned>(width),
              static_cast<unsigned>(height), static_cast<int>(depth), argv[3]);
  result = 0;

done:
  std::free(output_pixels);
  std::free(input_pixels);
  /* Runs the plugin's setdown and unloads it, even after a failed render. */
  if (aexlo_free(fx) != AEXLO_OK) {
    report("free");
    result = 1;
  }
  return result;
}
