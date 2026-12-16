// Records what llama.cpp does with a prompt that has images, for tests/qwen4_images.rs; qwen4_images.py builds and runs
// it, and cuts a recording down to what is committed. It links the reference's built libraries:
//   record <model.gguf> <mmproj.gguf> <outdir> <n_ubatch> <n_gen> <layers,comma> <prompt file> [<image>...]
// The prompt file has <__media__> where each image goes. Writes meta.json (the text chunks' tokens, the images' grids
// and positions, each greedy step's 5 best with their log probabilities), imageN.f32 (an image's embeddings),
// logits.f32 (the first step's), and a <tensor>.f32 for each traced tensor, its rows over the whole prompt. An image
// should fit one n_ubatch: in a later piece of one, llama.cpp looks up its first two tokens' n-grams by positions, which
// an image's tokens share, and finds the text before the image.
// NGL: layers on the GPUs (all); CTX: the context (8192); MMPROJ_GPU: the tower on a GPU too.
// CC0 1.0 Universal (see LICENSE.md).
#include "llama.h"
#include "ggml-backend.h"
#include "mtmd.h"
#include "mtmd-helper.h"
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <map>
#include <set>
#include <sstream>
#include <string>
#include <vector>

static std::set<std::string> wanted;
static std::map<std::string, std::vector<float>> got;
static std::map<std::string, std::vector<int32_t>> got_i;
static bool on = true;

static bool cb(ggml_tensor * t, bool ask, void *) {
    const bool w = on && wanted.count(t->name) > 0;
    if (ask) return w;
    if (w) {
        if (t->type == GGML_TYPE_F32) {
            std::vector<float> v(ggml_nelements(t));
            ggml_backend_tensor_get(t, v.data(), 0, v.size() * 4);
            auto & g = got[t->name];
            g.insert(g.end(), v.begin(), v.end());
        } else if (t->type == GGML_TYPE_I32) {
            std::vector<int32_t> v(ggml_nelements(t));
            ggml_backend_tensor_get(t, v.data(), 0, v.size() * 4);
            auto & g = got_i[t->name];
            g.insert(g.end(), v.begin(), v.end());
        }
    }
    return true;
}

static void dump(const std::string & path, const void * p, size_t n) {
    std::ofstream f(path, std::ios::binary);
    f.write((const char *) p, n);
}

int main(int argc, char ** argv) {
    if (argc < 8) return 2;
    const std::string out = argv[3];
    const int n_ub = atoi(argv[4]), n_gen = atoi(argv[5]);
    std::stringstream ls(argv[6]);
    std::string l;
    while (std::getline(ls, l, ',')) wanted.insert("l_last-" + l);
    wanted.insert("ple_embd");
    std::ifstream pf(argv[7]);
    std::stringstream pb; pb << pf.rdbuf();
    const std::string prompt = pb.str();

    llama_backend_init();
    auto mp = llama_model_default_params();
    const char * ngl = getenv("NGL");
    mp.n_gpu_layers = ngl ? atoi(ngl) : 999;
    llama_model * model = llama_model_load_from_file(argv[1], mp);
    if (!model) return 3;
    auto cp = llama_context_default_params();
    const char * ctx_n = getenv("CTX");
    cp.n_ctx = ctx_n ? atoi(ctx_n) : 8192; cp.n_batch = n_ub; cp.n_ubatch = n_ub; cp.n_seq_max = 1;
    cp.cb_eval = cb;
    llama_context * ctx = llama_init_from_model(model, cp);
    if (!ctx) return 4;
    auto vp = mtmd_context_params_default();
    vp.use_gpu = getenv("MMPROJ_GPU") != nullptr;
    vp.warmup = false;
    vp.n_threads = 12;
    mtmd_context * mc = mtmd_init_from_file(argv[2], model, vp);
    if (!mc) return 5;
    std::vector<const mtmd_bitmap *> bm;
    for (int i = 8; i < argc; i++) {
        auto r = mtmd_helper_bitmap_init_from_file(mc, argv[i], false, mtmd_helper_init_opt_default());
        if (!r.bitmap) return 6;
        bm.push_back(r.bitmap);
    }
    mtmd_input_text text{prompt.c_str(), prompt.size(), false, true};
    auto * chunks = mtmd_input_chunks_init();
    if (mtmd_tokenize(mc, chunks, &text, bm.data(), bm.size()) != 0) return 7;
    std::ostringstream meta;
    meta << "{\"chunks\":[";
    llama_pos past = 0;
    const size_t nc = mtmd_input_chunks_size(chunks);
    const int n_embd = llama_model_n_embd_inp(model);
    int img = 0;
    int64_t t0 = ggml_time_us();
    for (size_t i = 0; i < nc; i++) {
        auto * c = mtmd_input_chunks_get(chunks, i);
        if (i) meta << ",";
        if (mtmd_input_chunk_get_type(c) == MTMD_INPUT_CHUNK_TYPE_TEXT) {
            size_t n; auto * t = mtmd_input_chunk_get_tokens_text(c, &n);
            meta << "{\"tokens\":[";
            for (size_t k = 0; k < n; k++) meta << (k ? "," : "") << t[k];
            meta << "],\"pos\":" << past << "}";
            if (mtmd_helper_eval_chunk_single(mc, ctx, c, past, 0, n_ub, i + 1 == nc, &past) != 0) return 8;
        } else {
            auto * it = mtmd_input_chunk_get_tokens_image(c);
            const size_t n = mtmd_input_chunk_get_n_tokens(c);
            std::vector<mtmd_decoder_pos> pos(n);
            mtmd_helper_image_get_decoder_pos(it, past, pos.data());
            uint32_t mx = 0, my = 0;
            for (auto & p : pos) { mx = std::max(mx, p.x); my = std::max(my, p.y); }
            meta << "{\"image\":" << img << ",\"rows\":" << my - past + 1 << ",\"cols\":" << mx - past + 1 << ",\"pos\":" << past
                 << ",\"thw\":[";
            for (size_t k = 0; k < n; k++) meta << (k ? "," : "") << "[" << pos[k].t << "," << pos[k].y << "," << pos[k].x << "]";
            meta << "],\"n_pos\":" << mtmd_input_chunk_get_n_pos(c) << "}";
            if (mtmd_encode_chunk(mc, c) != 0) return 9;
            float * e = mtmd_get_output_embd(mc);
            dump(out + "/image" + std::to_string(img) + ".f32", e, n * n_embd * 4);
            if (mtmd_helper_decode_image_chunk(mc, ctx, c, e, past, 0, n_ub, &past, nullptr, nullptr) != 0) return 10;
            img++;
        }
    }
    llama_synchronize(ctx);
    fprintf(stderr, "prompt in %.1f ms (with the encoder)\n", (ggml_time_us() - t0) / 1e3);
    const llama_vocab * vocab = llama_model_get_vocab(model);
    const int nv = llama_vocab_n_tokens(vocab);
    meta << "],\"end_pos\":" << past << ",\"steps\":[";
    on = false;
    std::vector<llama_token> gen;
    std::string answer;
    for (int s = 0; s < n_gen; s++) {
        const float * lg = llama_get_logits_ith(ctx, -1);
        if (s == 0) dump(out + "/logits.f32", lg, (size_t) nv * 4);
        std::vector<int> ix(nv);
        for (int k = 0; k < nv; k++) ix[k] = k;
        std::partial_sort(ix.begin(), ix.begin() + 5, ix.end(), [&](int a, int b) { return lg[a] > lg[b]; });
        double m = lg[ix[0]], sum = 0;
        for (int k = 0; k < nv; k++) sum += std::exp(lg[k] - m);
        meta << (s ? "," : "") << "[";
        for (int k = 0; k < 5; k++) meta << (k ? "," : "") << "[" << ix[k] << "," << lg[ix[k]] - m - std::log(sum) << "]";
        meta << "]";
        const llama_token tok = ix[0];
        gen.push_back(tok);
        char buf[256];
        const int n = llama_token_to_piece(vocab, tok, buf, sizeof buf, 0, true);
        answer.append(buf, std::max(n, 0));
        if (llama_vocab_is_eog(vocab, tok)) break;
        auto * b = llama_batch_ext_init(ctx);
        const int id = llama_batch_ext_add_token(b, 0, tok);
        llama_batch_ext_set_pos(b, id, &past);
        llama_batch_ext_set_output_logits(b, id, true);
        past++;
        if (llama_process(ctx, LLAMA_PROCESS_TYPE_DECODE, b) != 0) return 11;
        llama_batch_ext_free(b);
    }
    meta << "],\"generated\":[";
    for (size_t k = 0; k < gen.size(); k++) meta << (k ? "," : "") << gen[k];
    meta << "]}";
    std::ofstream(out + "/meta.json") << meta.str();
    std::ofstream(out + "/answer.txt") << answer;
    for (auto & [n, v] : got) dump(out + "/" + n + ".f32", v.data(), v.size() * 4);
    for (auto & [n, v] : got_i) dump(out + "/" + n + ".i32", v.data(), v.size() * 4);
    printf("%s\n", answer.c_str());
    return 0;
}
