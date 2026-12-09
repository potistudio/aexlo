/*
 * Load an After Effects plugin through the aexlo C API, list its parameters,
 * render one frame and save it as a PPM image.
 *
 *     render <plugin> <out.ppm>
 *
 * Build (Windows, after `cargo build -p aexlo-capi`):
 *     clang render.c -I ../include -L ../../../target/debug -laexlo_capi.dll -o render.exe
 * and put aexlo_capi.dll next to render.exe.
 */

#define _CRT_SECURE_NO_WARNINGS /* fopen on MSVC */
#include <stdio.h>
#include <stdlib.h>

#include "aexlo.h"

#define WIDTH 320
#define HEIGHT 180

static int fail(const char *what) {
  char message[512];
  aexlo_last_error(message, sizeof message, NULL);
  fprintf(stderr, "%s: %s\n", what, message);
  return 1;
}

int main(int argc, char **argv) {
  if (argc != 3) {
    fprintf(stderr, "usage: %s <plugin> <out.ppm>\n", argv[0]);
    return 2;
  }
  if (aexlo_abi_version() != AEXLO_ABI_VERSION) {
    fprintf(stderr, "header and library versions differ\n");
    return 1;
  }

  AexloLoadOptions opts = {0};
  opts.struct_size = sizeof opts;
  opts.width = WIDTH;
  opts.height = HEIGHT;

  AexloInstance *fx = NULL;
  if (aexlo_load(argv[1], &opts, &fx) != AEXLO_OK) return fail("load");

  size_t count = 0;
  aexlo_param_count(fx, &count);
  for (size_t i = 1; i < count; i++) {
    char name[256];
    aexlo_param_name(fx, i, name, sizeof name, NULL);

    AexloParamInfo info = {0};
    info.struct_size = sizeof info;
    aexlo_param_info(fx, i, &info);

    AexloParamValue value;
    printf("%2zu %-24s kind %2d", i, name, info.kind);
    if (aexlo_get_param(fx, i, &value) == AEXLO_OK) {
      switch (value.kind) {
        case AEXLO_PARAM_FLOAT_SLIDER: printf("  = %g", value.v.f); break;
        case AEXLO_PARAM_FIXED_SLIDER: printf("  = %g", value.v.fixed); break;
        case AEXLO_PARAM_SLIDER: printf("  = %d", value.v.slider); break;
        case AEXLO_PARAM_ANGLE: printf("  = %g deg", value.v.angle); break;
        case AEXLO_PARAM_POINT: printf("  = (%g, %g)", value.v.point.x, value.v.point.y); break;
        case AEXLO_PARAM_CHECKBOX: printf("  = %s", value.v.checkbox ? "on" : "off"); break;
        case AEXLO_PARAM_POPUP: printf("  = choice %d", value.v.popup); break;
        case AEXLO_PARAM_COLOR:
          printf("  = rgba(%u, %u, %u, %u)", value.v.color.r, value.v.color.g, value.v.color.b, value.v.color.a);
          break;
        default: break;
      }
    }
    printf("\n");
  }

  AexloTime time = {0, 1, 30};
  if (aexlo_set_time(fx, time) != AEXLO_OK) return fail("set_time");
  if (aexlo_render(fx, AEXLO_RENDER_AUTO) != AEXLO_OK) return fail("render");

  uint32_t width = 0, height = 0;
  aexlo_output_info(fx, &width, &height, NULL);
  unsigned char *rgba = malloc((size_t)width * height * 4);
  AexloImage dst = {width, height, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, rgba};
  if (aexlo_read_output(fx, &dst) != AEXLO_OK) return fail("read_output");

  FILE *out = fopen(argv[2], "wb");
  if (!out) {
    perror(argv[2]);
    return 1;
  }
  fprintf(out, "P6\n%u %u\n255\n", width, height);
  for (size_t i = 0; i < (size_t)width * height; i++) fwrite(rgba + i * 4, 1, 3, out);
  fclose(out);
  free(rgba);

  if (aexlo_free(fx) != AEXLO_OK) return fail("free");
  printf("wrote %ux%u to %s\n", width, height, argv[2]);
  return 0;
}
