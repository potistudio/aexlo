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

#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <fstream>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "aexlo.h"

namespace {

constexpr std::uint32_t kWidth = 320;
constexpr std::uint32_t kHeight = 180;

// `aexlo_free` runs the plugin's setdown, so free on this thread when the
// unique_ptr goes out of scope. It cannot fail here except on a panic; report
// that without allocating, as a destructor must not throw.
struct InstanceDeleter {
  void operator()(AexloInstance *fx) const noexcept {
    if (fx == nullptr) return;
    if (aexlo_free(fx) != AEXLO_OK) {
      char message[512] = "";
      aexlo_last_error(message, sizeof message, nullptr);
      std::fprintf(stderr, "free: %s\n", message);
    }
  }
};

using Instance = std::unique_ptr<AexloInstance, InstanceDeleter>;

// The message of the last failed call on this thread. The API writes a NUL
// after `len` bytes, so ask for `len + 1` and then drop the NUL.
[[nodiscard]] std::string last_error() {
  std::size_t len = 0;
  aexlo_last_error(nullptr, 0, &len);
  std::string message(len + 1, '\0');
  aexlo_last_error(message.data(), message.size(), nullptr);
  message.resize(len);
  return message;
}

void report(std::string_view what) {
  const std::string message = last_error();
  std::fprintf(stderr, "%.*s: %s\n", static_cast<int>(what.size()), what.data(), message.c_str());
}

// Run one of the API's two-call string queries: length first, then the text
// into a buffer of that size plus its NUL. `std::nullopt` means the call
// failed.
template <class Query>
[[nodiscard]] std::optional<std::string> query_string(Query query) {
  std::size_t len = 0;
  if (query(nullptr, 0, &len) != AEXLO_OK) return std::nullopt;
  std::string text(len + 1, '\0');
  if (query(text.data(), text.size(), nullptr) != AEXLO_OK) return std::nullopt;
  text.resize(len);
  return text;
}

void print_value(const AexloParamValue &value) {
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
      std::printf("  = rgba(%u, %u, %u, %u)", static_cast<unsigned>(value.v.color.r),
                  static_cast<unsigned>(value.v.color.g),
                  static_cast<unsigned>(value.v.color.b),
                  static_cast<unsigned>(value.v.color.a));
      break;
    default: break;
  }
}

void list_params(AexloInstance *fx) {
  std::size_t count = 0;

  if (aexlo_param_count(fx, &count) != AEXLO_OK) {
    report("param_count");
    return;
  }

  for (std::size_t i = 1; i < count; ++i) {
    const auto name = query_string([&](char *buf, std::size_t cap, std::size_t *len) {
      return aexlo_param_name(fx, i, buf, cap, len);
    });
    if (!name) {
      report("param_name");
      continue;
    }

    AexloParamInfo info{};
    info.struct_size = sizeof info;
    if (aexlo_param_info(fx, i, &info) != AEXLO_OK) {
      report("param_info");
      continue;
    }

    std::printf("%2zu %-24s kind %2d", i, name->c_str(), static_cast<int>(info.kind));
    // Layers, groups and buttons have no value, so a failure is expected.
    AexloParamValue value{};
    if (aexlo_get_param(fx, i, &value) == AEXLO_OK) print_value(value);
    std::putchar('\n');
  }
}

[[nodiscard]] bool write_ppm(const char *path, std::uint32_t width, std::uint32_t height,
               const std::vector<std::uint8_t> &rgba) {
  std::ofstream out(path, std::ios::binary);
  if (!out) {
    std::fprintf(stderr, "%s: cannot open for writing\n", path);
    return false;
  }

  // PPM has no alpha, so drop every fourth byte.
  std::vector<char> rgb(static_cast<std::size_t>(width) * height * 3);
  for (std::size_t i = 0; i < rgb.size() / 3; ++i) {
    rgb[i * 3 + 0] = static_cast<char>(rgba[i * 4 + 0]);
    rgb[i * 3 + 1] = static_cast<char>(rgba[i * 4 + 1]);
    rgb[i * 3 + 2] = static_cast<char>(rgba[i * 4 + 2]);
  }
  out << "P6\n" << width << ' ' << height << "\n255\n";
  out.write(rgb.data(), static_cast<std::streamsize>(rgb.size()));
  out.close();
  if (!out) {
    std::fprintf(stderr, "%s: write failed\n", path);
    return false;
  }
  return true;
}

}  // namespace

int main(int argc, char **argv) {
  if (argc != 3) {
    std::fprintf(stderr, "usage: %s <plugin> <out.ppm>\n", argv[0]);
    return 2;
  }
  if (aexlo_abi_version() != AEXLO_ABI_VERSION) {
    std::fprintf(stderr, "header and library versions differ\n");
    return 1;
  }

  AexloLoadOptions opts{};
  opts.struct_size = sizeof opts;
  opts.width = kWidth;
  opts.height = kHeight;

  AexloInstance *raw = nullptr;
  if (aexlo_load(argv[1], &opts, &raw) != AEXLO_OK) {
    report("load");
    return 1;
  }
  const Instance fx(raw);

  list_params(fx.get());

  const AexloTime time{0, 1, 30};
  if (aexlo_set_time(fx.get(), time) != AEXLO_OK) {
    report("set_time");
    return 1;
  }
  if (aexlo_render(fx.get(), AEXLO_RENDER_AUTO) != AEXLO_OK) {
    report("render");
    return 1;
  }

  std::uint32_t width = 0;
  std::uint32_t height = 0;
  AexloDepth depth = AEXLO_DEPTH_U8;
  if (aexlo_output_info(fx.get(), &width, &height, &depth) != AEXLO_OK) {
    report("output_info");
    return 1;
  }

  std::vector<std::uint8_t> rgba(static_cast<std::size_t>(width) * height * 4);
  const AexloImage dst{width, height, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, rgba.data()};
  if (aexlo_read_output(fx.get(), &dst) != AEXLO_OK) {
    report("read_output");
    return 1;
  }
  if (!write_ppm(argv[2], width, height, rgba)) return 1;

  std::printf("wrote %ux%u at %d bpc to %s\n", static_cast<unsigned>(width),
              static_cast<unsigned>(height), static_cast<int>(depth), argv[2]);
  return 0;
}
