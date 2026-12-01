#pragma once

#include <cstddef>
#include <cstdint>

#ifdef _WIN32
  #define KIWI_RE_API __declspec(dllexport)
#else
  #define KIWI_RE_API __attribute__((visibility("default")))
#endif

extern "C" {
    /// Deobfuscate a signature/token string using XOR + rotating key schedule.
    /// Writes null-terminated output to `out_buf` (must be at least `input_len + 1`).
    /// Returns the number of bytes written, or -1 on invalid arguments.
    KIWI_RE_API int kiwi_re_deobfuscate(
        const char* input,
        size_t input_len,
        const char* key,
        size_t key_len,
        char* out_buf,
        size_t out_buf_len
    );

    /// Reverse and swap-pair transform used in signature cipher decoding.
    KIWI_RE_API int kiwi_re_sig_transform(
        const char* sig,
        size_t sig_len,
        int swap_index,
        char* out_buf,
        size_t out_buf_len
    );
}
