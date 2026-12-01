#include "re_crypto.hpp"
#include <cstring>
#include <iostream>
#include <string>
#include <vector>

int main(int argc, char** argv) {
    if (argc < 3) {
        std::cerr << "Usage: kiwi_re_cli <sig_transform|deobfuscate> <input> [param]\n";
        return 1;
    }

    std::string mode = argv[1];
    std::string input = argv[2];
    std::vector<char> out(input.size() + 1, '\0');

    if (mode == "sig_transform") {
        int swap_idx = (argc >= 4) ? std::stoi(argv[3]) : 0;
        int rc = kiwi_re_sig_transform(input.c_str(), input.size(), swap_idx, out.data(), out.size());
        if (rc < 0) return 1;
        std::cout << out.data() << "\n";
        return 0;
    }

    if (mode == "deobfuscate") {
        std::string key = (argc >= 4) ? argv[3] : "kiwi";
        int rc = kiwi_re_deobfuscate(input.c_str(), input.size(), key.c_str(), key.size(), out.data(), out.size());
        if (rc < 0) return 1;
        std::cout << out.data() << "\n";
        return 0;
    }

    std::cerr << "Unknown mode: " << mode << "\n";
    return 1;
}
