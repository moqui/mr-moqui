// Records llama.cpp's Qwen4 vision tower for tests/qwen4_vision.rs (plans/archive/Qwen4-Local.md, Vision): every named tensor of
// an image's graph, the output and the decoder's positions. Built against a llama.cpp built with its shared libraries:
//   g++ -O2 -o rec qwen4_vision.cpp -I$L/include -I$L/ggml/include -I$L/tools/mtmd -L$L/build/bin -lmtmd -lllama \
//       -lggml -lggml-base -Wl,-rpath,$L/build/bin
//   rec <body.gguf> <mmproj.gguf> <gpu 0|1> <flash 0|1> <width> <height> <pixels.rgb> <out dir> [<tensor>...]
// With tensors named, each goes to <out dir>/<name>.f32 (ggml's order) and its shape to shapes.txt (record on the CPU:
// a GPU's copies of the inputs have other names). With none it prints the time of four runs. The body is read for its
// vocabulary and widths alone. CC0 1.0 Universal (see LICENSE.md).
#include "llama.h"
#include "ggml.h"
#include "ggml-backend.h"
#include "mtmd.h"
#include <chrono>
#include <cstdio>
#include <cstring>
#include <set>
#include <string>
#include <vector>
struct Rec { std::set<std::string> names; std::string dir; FILE * shapes; bool raw = false; };
static void dump(Rec * r, const ggml_tensor * t, const char * name) {
    std::vector<uint8_t> buf(ggml_nbytes(t));
    ggml_backend_tensor_get(t, buf.data(), 0, buf.size());
    std::vector<float> out; out.reserve(ggml_nelements(t));
    for (int64_t l = 0; l < t->ne[3]; l++) for (int64_t k = 0; k < t->ne[2]; k++) for (int64_t j = 0; j < t->ne[1]; j++) for (int64_t i = 0; i < t->ne[0]; i++) {
        const uint8_t * p = buf.data() + l*t->nb[3] + k*t->nb[2] + j*t->nb[1] + i*t->nb[0];
        out.push_back(t->type == GGML_TYPE_F16 ? ggml_fp16_to_fp32(*(const ggml_fp16_t *) p) : *(const float *) p);
    }
    FILE * f = fopen((r->dir + "/" + name + ".f32").c_str(), "wb");
    fwrite(out.data(), 4, out.size(), f); fclose(f);
    fprintf(r->shapes, "%s %ld %ld %ld %ld %s\n", name, (long)t->ne[0], (long)t->ne[1], (long)t->ne[2], (long)t->ne[3], ggml_type_name(t->type));
}
static bool cb(ggml_tensor * t, bool ask, void * u) {
    Rec * r = (Rec *) u;
    if (ask) return r->names.count(t->name) || (!r->raw && r->names.count("inp_raw"));
    if (!r->raw && r->names.count("inp_raw")) for (int i = 0; i < 2; i++) if (t->src[i] && std::string(t->src[i]->name).find("inp_raw") == 0) { dump(r, t->src[i], "inp_raw"); r->raw = true; break; }
    if (r->names.count(t->name)) dump(r, t, t->name);
    return true;
}
int main(int c, char ** v) {
    ggml_backend_load_all();
    auto mp = llama_model_default_params(); mp.no_alloc = true; mp.n_gpu_layers = 0; mp.load_mode = LLAMA_LOAD_MODE_NONE;
    llama_model * m = llama_model_load_from_file(v[1], mp);
    if (!m) { fprintf(stderr, "no text model\n"); return 1; }
    Rec r; for (int i = 9; i < c; i++) r.names.insert(v[i]); r.dir = v[8];
    r.shapes = fopen((r.dir + "/shapes.txt").c_str(), "w");
    auto p = mtmd_context_params_default();
    p.use_gpu = atoi(v[3]); p.flash_attn_type = atoi(v[4]) ? LLAMA_FLASH_ATTN_TYPE_ENABLED : LLAMA_FLASH_ATTN_TYPE_DISABLED;
    p.warmup = false; p.n_threads = 12; p.print_timings = true;
    if (!r.names.empty()) { p.cb_eval = cb; p.cb_eval_user_data = &r; }
    mtmd_context * x = mtmd_init_from_file(v[2], m, p);
    if (!x) return 1;
    int w = atoi(v[5]), h = atoi(v[6]); std::vector<unsigned char> rgb((size_t) w*h*3);
    FILE * f = fopen(v[7], "rb"); if (!f || fread(rgb.data(), 1, rgb.size(), f) != rgb.size()) { fprintf(stderr, "bad rgb\n"); return 1; } fclose(f);
    mtmd_bitmap * b = mtmd_bitmap_init(w, h, rgb.data());
    mtmd_input_chunks * ch = mtmd_input_chunks_init();
    mtmd_input_text t{}; t.text = mtmd_default_marker(); t.text_len = strlen(t.text); t.add_special = false; t.parse_special = true;
    const mtmd_bitmap * bs[1] = { b };
    int e = mtmd_tokenize(x, ch, &t, bs, 1); if (e) { fprintf(stderr, "tokenize %d\n", e); return 1; }
    for (size_t i = 0; i < mtmd_input_chunks_size(ch); i++) {
        auto * k = mtmd_input_chunks_get(ch, i);
        if (mtmd_input_chunk_get_type(k) != MTMD_INPUT_CHUNK_TYPE_IMAGE) continue;
        size_t n = mtmd_input_chunk_get_n_tokens(k);
        for (int rep = 0; rep < (r.names.empty() ? 4 : 1); rep++) {
            auto s = std::chrono::steady_clock::now();
            if (mtmd_encode_chunk(x, k)) return 1;
            fprintf(stderr, "REC encode %zu tokens %.1f ms\n", n, std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - s).count());
        }
        f = fopen((r.dir + "/output.f32").c_str(), "wb"); fwrite(mtmd_get_output_embd(x), 4, n * llama_model_n_embd_inp(m), f); fclose(f);
        fprintf(r.shapes, "output %d %zu 1 1 f32\n", llama_model_n_embd_inp(m), n);
        auto * it = mtmd_input_chunk_get_tokens_image(k);
        for (size_t q : {(size_t)0, (size_t)1, n - 1}) { auto d = mtmd_image_tokens_get_decoder_pos(it, 10, q); fprintf(r.shapes, "# pos %zu t %d x %d y %d\n", q, (int)d.t, (int)d.x, (int)d.y); }
    }
    fclose(r.shapes); return 0;
}
