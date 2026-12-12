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

#include <cctype>
#include <charconv>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <fstream>
#include <limits>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <system_error>
#include <vector>

#include "aexlo.h"

namespace {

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

struct Image {
  std::uint32_t width = 0;
  std::uint32_t height = 0;
  std::vector<std::uint8_t> rgba;
};

// Read the next PPM header token, skipping whitespace and `#` comments.
[[nodiscard]] std::optional<std::string> next_token(std::istream &in) {
  char c = 0;
  while (in.get(c)) {
    if (c == '#') {
      in.ignore(std::numeric_limits<std::streamsize>::max(), '\n');
    } else if (!std::isspace(static_cast<unsigned char>(c))) {
      break;
    }
  }
  if (!in) return std::nullopt;

  std::string token;
  token.push_back(c);
  while (in.get(c) && !std::isspace(static_cast<unsigned char>(c))) token.push_back(c);
  return token;
}

[[nodiscard]] std::optional<std::uint32_t> parse_number(const std::string &token) {
  std::uint32_t value = 0;
  const auto [end, error] = std::from_chars(token.data(), token.data() + token.size(), value);
  if (error != std::errc{} || end != token.data() + token.size() ||
      value > static_cast<std::uint32_t>(AEXLO_MAX_SIZE)) {
    return std::nullopt;
  }
  return value;
}

[[nodiscard]] std::optional<Image> read_ppm(const char *path) {
  std::ifstream in(path, std::ios::binary);
  if (!in) {
    std::fprintf(stderr, "%s: cannot open\n", path);
    return std::nullopt;
  }

  const auto magic = next_token(in);
  const auto width_token = next_token(in);
  const auto height_token = next_token(in);
  const auto maxval_token = next_token(in);
  if (!magic || !width_token || !height_token || !maxval_token || *magic != "P6") {
    std::fprintf(stderr, "%s: expected a P6 PPM\n", path);
    return std::nullopt;
  }

  const auto width = parse_number(*width_token);
  const auto height = parse_number(*height_token);
  const auto maxval = parse_number(*maxval_token);
  if (!width || !height || *width == 0 || *height == 0 || !maxval || *maxval != 255) {
    std::fprintf(stderr, "%s: expected a P6 PPM with maxval 255, up to %d by %d\n", path,
                 AEXLO_MAX_SIZE, AEXLO_MAX_SIZE);
    return std::nullopt;
  }

  const std::size_t pixels = static_cast<std::size_t>(*width) * *height;
  std::vector<std::uint8_t> rgb(pixels * 3);
  in.read(reinterpret_cast<char *>(rgb.data()), static_cast<std::streamsize>(rgb.size()));
  if (static_cast<std::size_t>(in.gcount()) != rgb.size()) {
    std::fprintf(stderr, "%s: the pixel data ends early\n", path);
    return std::nullopt;
  }

  Image image;
  image.width = *width;
  image.height = *height;
  image.rgba.resize(pixels * 4);
  for (std::size_t i = 0; i < pixels; ++i) {
    image.rgba[i * 4 + 0] = rgb[i * 3 + 0];
    image.rgba[i * 4 + 1] = rgb[i * 3 + 1];
    image.rgba[i * 4 + 2] = rgb[i * 3 + 2];
    image.rgba[i * 4 + 3] = 255;
  }
  return image;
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
  if (argc != 4) {
    std::fprintf(stderr, "usage: %s <plugin> <in.ppm> <out.ppm>\n", argv[0]);
    return 2;
  }
  if (aexlo_abi_version() != AEXLO_ABI_VERSION) {
    std::fprintf(stderr, "header and library versions differ\n");
    return 1;
  }

  auto image = read_ppm(argv[2]);
  if (!image) return 1;

  // Setup sees the image's size, so the plugin can size its input layer.
  AexloLoadOptions opts{};
  opts.struct_size = sizeof opts;
  opts.width = image->width;
  opts.height = image->height;

  AexloInstance *raw = nullptr;
  if (aexlo_load(argv[1], &opts, &raw) != AEXLO_OK) {
    report("load");
    return 1;
  }
  const Instance fx(raw);

  if (const auto about = query_string([&](char *buf, std::size_t cap, std::size_t *len) {
        return aexlo_about(fx.get(), buf, cap, len);
      })) {
    std::printf("%s\n", about->c_str());
  }

  // Rows are packed, so `row_bytes` is 0; aexlo copies the pixels during this
  // call, so `image` only has to outlive it.
  const AexloImage input{image->width, image->height, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0,
                         image->rgba.data()};
  if (aexlo_set_input(fx.get(), &input) != AEXLO_OK) {
    report("set_input");
    return 1;
  }
  // The output size does not follow the input, so set it too.
  if (aexlo_set_output_size(fx.get(), image->width, image->height) != AEXLO_OK) {
    report("set_output_size");
    return 1;
  }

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

  std::vector<std::uint8_t> output(static_cast<std::size_t>(width) * height * 4);
  // `read_output` converts the plugin's depth and channel order to this.
  const AexloImage dst{width, height, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, output.data()};
  if (aexlo_read_output(fx.get(), &dst) != AEXLO_OK) {
    report("read_output");
    return 1;
  }
  if (!write_ppm(argv[3], width, height, output)) return 1;

  std::printf("rendered %ux%u at %d bpc to %s\n", static_cast<unsigned>(width),
              static_cast<unsigned>(height), static_cast<int>(depth), argv[3]);
  return 0;
}
