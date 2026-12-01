#include "re_crypto.hpp"
#include <algorithm>
#include <cstring>

extern "C" {

int kiwi_re_deobfuscate(
    const char* input,
    size_t input_len,
    const char* key,
    size_t key_len,
    char* out_buf,
    size_t out_buf_len
) {
    if (!input || !key || !out_buf || key_len == 0 || out_buf_len < input_len + 1) {
        return -1;
    }

    for (size_t i = 0; i < input_len; ++i) {
        uint8_t k = static_cast<uint8_t>(key[i % key_len]);
        uint8_t rot = static_cast<uint8_t>((k + (i & 0xFF)) & 0xFF);
        out_buf[i] = static_cast<char>(static_cast<uint8_t>(input[i]) ^ rot);
    }
    out_buf[input_len] = '\0';
    return static_cast<int>(input_len);
}

int kiwi_re_sig_transform(
    const char* sig,
    size_t sig_len,
    int swap_index,
    char* out_buf,
    size_t out_buf_len
) {
    if (!sig || !out_buf || out_buf_len < sig_len + 1) {
        return -1;
    }

    std::memcpy(out_buf, sig, sig_len);
    std::reverse(out_buf, out_buf + sig_len);

    if (sig_len > 0 && swap_index > 0) {
        size_t idx = static_cast<size_t>(swap_index) % sig_len;
        std::swap(out_buf[0], out_buf[idx]);
    }

    out_buf[sig_len] = '\0';
    return static_cast<int>(sig_len);
}

}
