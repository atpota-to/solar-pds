# Small, efficient open-weight LLMs for very low-power hardware (state as of late November 2026)

Scope: open models from about 0.3B to about 30B total parameters, including small MoEs, for a self-contained device such as a Raspberry Pi 5 with 8 or 16 GB. Research date is 2026-11-28. Most quality numbers are vendor-reported, and each one is labeled as such. Pre-2026 information is marked **[older]**.

---

## 1. Notable small open-weight model families and releases (as of Nov 2026)

### Takeaway
The edge tier in late 2026 is led by **Qwen3.5 Small (0.8B/2B/4B/9B, Mar 2026)**, **Google Gemma 4 (E2B/E4B Apr 2026, 12B Jun 2026, all Apache 2.0, with official QAT checkpoints)** and **Liquid AI (LFM2.5-8B-A1B MoE May 2026, LFM3 ~2B family Oct 2026)**. **gpt-oss-20b [older, Aug 2025]** is still the main "fits in 16 GB" MoE reasoning model; no successor was found. Several expected releases did not happen: there is no Phi-5, no SmolLM4, no new small Llama (Meta moved to "Muse", and its 30B Muse Glimmer is Apache 2.0), no gpt-oss successor, no Granite 4.1/5 and no new BitNet. At the top of the size range, the best open models (Qwen3.6/3.8-27B, Muse Glimmer 30B, Qwen3.6-35B-A3B) do not fit a 16 GB board at Q4.

### Cited Findings

**Qwen (Alibaba)**
- Qwen3.5 Small series released March 2, 2026: four dense models (0.8B, 2B, 4B, 9B), with base and instruct versions, natively multimodal (vision), 262K context, Apache 2.0 — [Artificial Analysis](https://artificialanalysis.ai/articles/qwen3-5-small-models); [VentureBeat](https://venturebeat.com/technology/alibabas-small-open-source-qwen3-5-9b-beats-openais-gpt-oss-120b-and-can-run)
- Qwen3.5 Small uses the same hybrid Gated DeltaNet (linear-attention) design as the rest of the Qwen3.5 family. Reported caveat: in reasoning mode the small models "have a strong tendency to get stuck in endless loops" unless temperature and sampling are tuned — [Heise](https://heise.de/-11210875) (via search summary)
- Qwen3.5 medium models (27B, 35B-A3B, 122B-A10B) released Feb 24, 2026; flagship 397B-A17B released Feb 16, 2026 — [QwenLM GitHub (Qwen3.8 README news list)](https://github.com/QwenLM/Qwen3.8)
- Qwen3.6-35B-A3B (35B total / 3B active) released 2026-04-16; Qwen3.6-27B dense released 2026-04-22; both Apache 2.0 — [QwenLM GitHub](https://github.com/QwenLM/Qwen3.8); [Morph ranking (aggregator)](https://www.morphllm.com/best-open-source-llm)
- Qwen3.8-27B (dense, Apache-2.0, 64 layers, 3:1 Gated DeltaNet:Gated Attention pattern, MTP, vision and video, 262K native context extensible to 1M) released ~Aug 13–14, 2026. Qwen3.8-2.4T-A95B also released. **No official small Qwen3.8 models (4B/9B/35B-A3B) were found**; Hugging Face discussion threads ask for them — [Qwen3.8-27B model card](https://huggingface.co/Qwen/Qwen3.8-27B); [QwenLM GitHub](https://github.com/QwenLM/Qwen3.8)
- "Qwen3.8-4B" on Hugging Face is an unofficial third-party distillation (Empero) of Qwen3.8-2.4T into the Qwen3.5-4B architecture — [empero-ai/Qwen3.8-4B](https://huggingface.co/empero-ai/Qwen3.8-4B)
- Qwen3.8-Flash-Next (125B / 6B active) is reportedly licensed under a "Qwen Community License 1.0", not Apache — [Morph (aggregator, citing HF card)](https://www.morphllm.com/best-open-source-llm)

**Google Gemma**
- Gemma 4 released April 2, 2026 in E2B, E4B, 26B MoE (3.8B active) and 31B dense sizes. E2B/E4B have 128K context and 26B/31B have 256K. All take image and video input; E2B/E4B also take native audio. 140+ languages, native function calling and structured JSON output. **Apache 2.0** (earlier Gemma used the custom Gemma license). Google names Raspberry Pi and Jetson Orin Nano as targets. Day-one support in llama.cpp, MLX, Ollama, LM Studio, vLLM and Transformers — [Google blog](https://blog.google/innovation-and-ai/technology/developers-tools/gemma-4/)
- Gemma 4 E2B has 2.3B effective / 5.1B total parameters (35 layers) and E4B has 4.5B effective / 8B total (42 layers). Both use Per-Layer Embeddings (PLE) and a 512-token sliding window, with a ~150M vision encoder and a ~300M audio encoder — [Gemma 4 E4B model card](https://huggingface.co/google/gemma-4-E4B-it)
- E2B/E4B are the basis for Gemini Nano 4 on Android — [Google blog](https://blog.google/innovation-and-ai/technology/developers-tools/gemma-4/)
- Gemma 4 12B released June 3, 2026, Apache 2.0. It is "encoder-free": vision goes through a lightweight embedding module, and raw 16 kHz audio is sliced into 40 ms frames and projected straight into the LLM. It ships with Multi-Token Prediction drafters. Google says it approaches the 26B MoE on standard benchmarks at less than half the memory and runs on 16 GB laptops — [Google blog](https://blog.google/innovation-and-ai/technology/developers-tools/introducing-gemma-4-12b/)
- Gemma 4 QAT checkpoints released ~June 5, 2026: Q4_0 GGUF QAT for all sizes, plus a mobile format for E2B/E4B (static activations, channel-wise quantization, 2-bit compression of token-generating layers, compressed embeddings and KV cache) that brings E2B to ~1 GB — [Google QAT blog](https://blog.google/innovation-and-ai/technology/developers-tools/quantization-aware-training-gemma-4/). w4a16 compressed-tensors QAT checkpoints exist for vLLM — [HF: gemma-4-E4B-it-qat-w4a16-ct](https://huggingface.co/google/gemma-4-E4B-it-qat-w4a16-ct)
- Gemma 3 27B **[older]** remains under the Gemma license — [Morph](https://www.morphllm.com/best-open-source-llm)

**Liquid AI (LFM)**
- LFM2.5-8B-A1B (8.3B total / 1.5B active MoE; 24 layers = 18 double-gated short-conv + 6 GQA; 128K context; 38T training tokens; always-on reasoning; 10 languages; day-one llama.cpp/MLX/vLLM/SGLang, GGUF and ONNX builds) released ~May 28, 2026 under "LFM Open License v1.0" — [HF model card](https://huggingface.co/LiquidAI/LFM2.5-8B-A1B); [Liquid blog](https://www.liquid.ai/en/blog/lfm2-5-8b-a1b)
- LFM3 announced October 27, 2026: six ~2B models branched from LFM3-1.7B-Base (text LFM3-1.7B with 256K context; LFM3-VL-2B with video input; LFM3-Audio-2B with speech in/out in 18 languages; LFM3-Omni-2B; d1-2B and d1-Omni-2B "decision" models). Architecture is a "tri-hybrid" of 24 layers: 13 gated short-conv, 5 sliding-window attention (256-token window) and 6 global attention, pretrained on 22T tokens. Runtimes: llama.cpp, MLX, vLLM, SGLang, plus Ollama and LM Studio as partners. **The blog does not name the license** — [Liquid AI LFM3 blog](https://www.liquid.ai/blog/lfm3)
- The LFM2.5 line also includes LFM2.5-2.6B, LFM2.5-VL-3B and LFM2.5-Audio-1.5B — [Liquid AI LFM3 blog](https://www.liquid.ai/blog/lfm3); [HF blog LFM2.5-VL-3B](https://huggingface.co/blog/LiquidAI/lfm2-5-vl-3b). An LFM2.5-24B-A2B (called "the largest and final" LFM2.5) dated Oct 13, 2026 is reported only by a secondary site and is not mentioned in Liquid's LFM3 post — [tech-insider.org (unverified)](https://tech-insider.org/liquid-ai-lfm2-5-24b-a2b-launch-2026/)

**OpenAI**
- gpt-oss-20b **[older, Aug 5, 2025]**: 21B total / 3.6B active MoE, MoE layers natively trained in MXFP4, "runs within 16GB of memory", Apache 2.0 — [OpenAI](https://openai.com/index/introducing-gpt-oss/); [Unsloth GGUF page](https://huggingface.co/unsloth/gpt-oss-20b-GGUF)
- No gpt-oss successor or 2026 OpenAI open-weight release was found — [search of TechCrunch/OpenAI coverage](https://www.techcrunch.com/2025/08/05/openai-launches-two-open-ai-reasoning-models)

**Meta (Llama → Muse)**
- No new small Llama (1B/3B) in 2026. Llama 3.2 1B/3B **[older, 2024]** remain Meta's smallest models. Meta released **Muse Glimmer** (30B dense including a ~1.8B vision encoder; ~60 GB BF16 / ~18 GB 4-bit; 3:1 sliding-window:global attention; 128K context) on Aug 10, 2026 under **Apache 2.0**, Meta's first Apache release — [Artificial Analysis](https://artificialanalysis.ai/articles/muse-glimmer); [Fortune](https://fortune.com/2026/08/10/meta-brandishes-open-source-ai-models-again-as-zuckerberg-media-blitz-emphasizes-battle-against-chinese-rivals/); [Phoronix](https://www.phoronix.com/news/Meta-Muse-Glimmer)
- Meta's "Muse Spark Open" (816B / 42B active, Oct 15, 2026, Muse Model License) is far outside edge scope — [Morph](https://www.morphllm.com/best-open-source-llm)

**Microsoft Phi and BitNet**
- No Phi-5 found. The latest Phi is Phi-4-reasoning-vision-15B (March 2026, 15B vision-language model that decides whether to reason). The series is MIT-licensed per Wikipedia's infobox — [Wikipedia: Phi](https://en.wikipedia.org/wiki/Phi_(language_model))
- BitNet b1.58 2B4T **[older, Apr 2025]**: native 1.58-bit (ternary) 2B model trained on 4T tokens, with open weights and CPU/GPU inference code — [arXiv 2504.12285](https://arxiv.org/html/2504.12285v1). No new BitNet model in 2026 was found. Tether's QVAC team published a LoRA fine-tuning framework for BitNet in March 2026 — [HF blog (QVAC)](https://huggingface.co/blog/qvac/fabric-llm-finetune-bitnet). One commentator says some sources give the release date as April 2026; the arXiv ID indicates April 2025 — [Substack](https://smallaimodel.substack.com/p/the-existence-proof)

**IBM Granite**
- Granite 4.0 **[older, Oct 2025]**: hybrid Mamba-2/transformer ("mostly Mamba layers with a small number of attention layers"). IBM claims >70% RAM reduction for long inputs and concurrent batches vs. conventional transformers — [IBM](https://www.ibm.com/new/announcements/ibm-granite-4-0-hyper-efficient-high-performance-hybrid-models)
- Granite 4.0 Nano (Oct 28, 2025, Apache 2.0): H-1B (~1.5B, hybrid), H-350M (hybrid), and plain-transformer 1B and 350M variants for runtimes without hybrid support — [HF blog](https://huggingface.co/blog/ibm-granite/granite-4-nano); [itsfoss](https://itsfoss.com/news/ibm-granite-4-nano/)
- No Granite 4.1/5 or other 2026 Granite release surfaced in searches (see Gaps).

**Mistral**
- Ministral 3 **[Dec 2025]**: 3B, 8B and 14B, each in base, instruct and reasoning variants, all with image understanding, Apache 2.0. Derived from Mistral Small 3.1 through distillation-based pruning — [Mistral](https://mistral.ai/news/mistral-3); [arXiv 2601.08584](https://arxiv.org/html/2601.08584v1)

**Hugging Face SmolLM**
- SmolLM3-3B **[older, Jul 8, 2025]**: 3B, ~11.2T tokens, 64K trained context extended to 128K with YaRN, six European languages, dual-mode reasoning (/think, /no_think). Full recipe, data mixtures, configs, intermediate checkpoints and the SmolTalk2 post-training data are released — [HF blog](https://www.huggingface.co/blog/smollm3). No official SmolLM4; only a community forum proposal exists — [HF forum](https://discuss.huggingface.co/t/train-a-fully-open-smollm4-750m-model/175922)

**AllenAI OLMo**
- Olmo 3 **[Nov 2025]**: fully open 7B and 32B (Base/Think/Instruct), ~65K context, Dolma 3 (~6T tokens), Apache 2.0 — [arXiv 2512.13961](https://arxiv.org/abs/2512.13961); [The Decoder](https://the-decoder.com/olmo-3-debuts-as-the-first-fully-open-thinking-model-with-step-by-step-logic-exposed-to-users/)
- **Olmo Hybrid 7B (early March 2026)**: fully open. It replaces Olmo 3's sliding-window attention with Gated DeltaNet in a 3:1 DeltaNet:attention pattern and was trained on 6T tokens. Ai2 says it matches Olmo 3 MMLU with 49% fewer tokens, and it scores RULER 85.0 at 64K vs. 70.9 for Olmo 3 7B. HF Transformers support exists (allenai/OLMo-Hybrid-7B) — [Ai2 blog](https://allenai.org/blog/olmohybrid); [arXiv 2604.03444](https://arxiv.org/abs/2604.03444); [Transformers docs](https://huggingface.co/docs/transformers/model_doc/olmo_hybrid)
- No "Olmo 4" was found. Ai2's Oct 2026 "Olmo-core 3" is training infrastructure, not a model — [Ai2 news (via search)](https://allenai.org/news)

**NVIDIA Nemotron**
- Nemotron 3 Nano 30B-A3B **[Dec 2025]**: hybrid Mamba-2/Transformer MoE (mostly Mamba-2, a few GQA layers, MoE in place of FFN), up to 1M context — [arXiv 2512.20848](https://arxiv.org/html/2512.20848v1); [HF blog](https://huggingface.co/blog/nvidia/nemotron-3-nano-efficient-open-intelligent-models). There is also a compact Nemotron 3 Nano 4B (mostly Mamba-2, four attention layers), compressed from Nemotron Nano 9B v2 — [Raschka architecture gallery](https://sebastianraschka.com/llm-architecture-gallery/models/nemotron-3-nano-4b/). Nemotron 3 Nano Omni (vision+audio+language MoE for edge agents) is reportedly under the NVIDIA Open Model Agreement — [TNW](https://thenextweb.com/news/nvidia-nemotron-nano-omni-multimodal-agent-edge)

**DeepSeek**
- DeepSeek-R1 is MIT-licensed and its license permits distillation — [Morph](https://www.morphllm.com/best-open-source-llm). 2026 DeepSeek releases (V4-Flash 284B/13B, V4.1-Flash 552B) are all far above edge scale — [Morph](https://www.morphllm.com/best-open-source-llm). No new small 2026 DeepSeek distills were found.

**Other names seen**
- MiniCPM5-2B appears as a comparison point in Liquid's LFM3 post — [Liquid AI](https://www.liquid.ai/blog/lfm3). Falcon-H1R-7B and Nemotron Nano 9B V2 appear in Artificial Analysis's sub-10B comparison — [Artificial Analysis](https://artificialanalysis.ai/articles/qwen3-5-small-models)

### Inferences
- For a replicable Pi-class device in Nov 2026, the realistic shortlist is: Qwen3.5-0.8B/2B/4B/9B; Gemma 4 E2B/E4B (and 12B on 16 GB); LFM3-1.7B / LFM2.5-8B-A1B (license caveat in §5); Granite 4.0 Nano H-1B; SmolLM3-3B or Olmo 3/Olmo Hybrid 7B if full openness matters; Ministral 3 3B/8B/14B; and gpt-oss-20b as the "largest that fits in 16 GB" option.
- The June–November 2026 releases that matter at edge scale are Gemma 4 12B, Gemma 4 QAT and LFM3. The other big mid-2026 releases (Qwen3.8, Muse Glimmer, Kimi, DeepSeek V4.x, GLM-5.x) are 27B+ dense or huge MoEs that are not practical on a Pi.
- Qwen's newest generation (3.6/3.8) has no new small models, so Qwen3.5 Small (March 2026) is still the current Qwen edge generation.

### Gaps
- No official confirmation of LFM2.5-24B-A2B, and its specs and license are unverified.
- LFM3's license is not stated on the announcement page. LFM2.5 uses LFM Open License v1.0, and LFM3 probably does too, but this was not verified.
- Searches found no 2026 Granite release. A Granite 4.x update may exist that the searches missed.
- No details found on MiniCPM5-2B, Nemotron 3 Nano 4B's license or release date, or Gemma 3n **[older, 2025]** specifics. The Gemma 3n generation was not researched, and Gemma 4 E-models supersede it.
- Liquid's LFM3 post mentions "GPT-5.6 Luna" in a vision comparison. Whether that model is open-weight was not verified.

---

## 2. Architectural trends that matter for edge devices

### Takeaway
Nearly every 2026 edge-relevant release has dropped pure full attention. The replacements are (a) **hybrid linear-attention/SSM/convolution layers mixed with a few attention layers** (Qwen3.5/3.8 Gated DeltaNet 3:1; Olmo Hybrid; LFM conv+attention; Granite 4.0-H and Nemotron 3 Mamba-2) and (b) **sliding-window + global attention mixes** (Gemma 4, Muse Glimmer). Both shrink KV-cache memory for long contexts. Other trends: **small-active-parameter MoEs** (LFM2.5-8B-A1B at 1.5B active, gpt-oss-20b at 3.6B, Gemma 4 26B-A4B at ~4B, Qwen 35B-A3B at 3B); **first-party QAT and native low-precision weights** (Gemma 4 QAT, gpt-oss MXFP4, BitNet ternary); and **native multimodality in small models** (Qwen3.5 Small vision; Gemma 4 E2B/E4B/12B vision+audio; LFM3 audio/vision/omni).

### Cited Findings
- **KV-cache savings from hybrids:** At a full 128K-token context the KV cache is 1.6 GB for LFM3-1.7B, 4.3 GB for Qwen3.5-4B and 5.6 GB for MiniCPM5-2B. LFM3-1.7B at Q4_0 / 32K context on llama.cpp reportedly decodes 1.8–2.8× faster than the next model on three devices, with the least memory (vendor) — [Liquid AI](https://www.liquid.ai/blog/lfm3)
- IBM claims Granite 4.0-H needs >70% less RAM for long inputs and multiple concurrent batches than conventional transformers (vendor) — [IBM](https://www.ibm.com/new/announcements/ibm-granite-4-0-hyper-efficient-high-performance-hybrid-models)
- Muse Glimmer (3 sliding-window layers per global layer) needs only ~1.8 GB of KV cache at 128K — [Artificial Analysis](https://artificialanalysis.ai/articles/muse-glimmer)
- Qwen3.8-27B layout: 16 blocks of (3× Gated DeltaNet + FFN, then 1× Gated Attention + FFN), with 4 KV heads in the attention layers — [HF model card](https://huggingface.co/Qwen/Qwen3.8-27B)
- Olmo Hybrid's controlled study (same data and recipe) reports ~2× pretraining data efficiency and better long-context RULER (85.0 vs 70.9 at 64K) from swapping in Gated DeltaNet — [Ai2](https://allenai.org/blog/olmohybrid)
- **Runtime support caveat:** IBM ships non-hybrid transformer variants of Granite 4.0 Nano for "runtimes without hybrid support such as llama.cpp" at launch — [HF blog](https://huggingface.co/blog/ibm-granite/granite-4-nano) (via search summary). By 2026, Qwen3.5's hybrid architecture runs in llama.cpp as GGUF arch `qwen35` — [Unsloth Qwen3.5-4B GGUF](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF). LFM2.5/LFM3 have day-one llama.cpp support — [HF model card](https://huggingface.co/LiquidAI/LFM2.5-8B-A1B); [Liquid](https://www.liquid.ai/blog/lfm3)
- **Per-Layer Embeddings (PLE):** Gemma 4 E-models keep a large share of parameters in per-layer embedding tables (E2B: 2.3B effective vs 5.1B total) — [Gemma 4 card](https://huggingface.co/google/gemma-4-E4B-it). On a Pi 5, LiteRT-LM memory-maps these embeddings. Peak RAM was 1,432 MB for Gemma 4 E2B in LiteRT-LM (QAT) vs 4,406 MB in llama.cpp/Ollama Q4_0 — [Raspberry Pi blog, Aug 2026](https://raspberrypi.com/news/mastering-edge-ai-on-raspberry-pi-with-litert-and-gemma)
- **QAT:** Gemma 4's official QAT checkpoints are said to beat standard post-training quantization (no numbers given). They cover Q4_0 GGUF for llama.cpp and a mobile format with 2-bit token-generation layers that brings E2B to ~1 GB, or under 1 GB text-only without PLE — [Google QAT blog](https://blog.google/innovation-and-ai/technology/developers-tools/quantization-aware-training-gemma-4/)
- **Native low-precision:** gpt-oss-20b's MoE layers were trained natively in MXFP4, so its GGUF quants barely shrink (Q4_K_M 11.6 GB vs F16 13.8 GB) — [Unsloth](https://huggingface.co/unsloth/gpt-oss-20b-GGUF). BitNet b1.58 2B4T is natively ternary — [arXiv](https://arxiv.org/html/2504.12285v1). One critique: low-bit weights are favored by scaling laws mainly for undertrained models, and their weaknesses show as training tokens increase — [Wikiwand: Ternary LLM (via search summary)](https://www.wikiwand.com/en/articles/Ternary_large_language_model)
- **Small-active MoE:** LFM2.5-8B-A1B is 8.3B total / 1.5B active, and Liquid claims ~30 tok/s on a phone (vendor) — [HF](https://huggingface.co/LiquidAI/LFM2.5-8B-A1B); [Liquid blog (via search summary)](https://www.liquid.ai/en/blog/lfm2-5-8b-a1b). Gemma 4 26B MoE activates 3.8B — [Google](https://blog.google/innovation-and-ai/technology/developers-tools/gemma-4/)
- **Multi-token prediction (MTP)** for faster decoding ships with Gemma 4 12B (and as MTP QAT checkpoints) and with Qwen3.8-27B — [Google 12B blog](https://blog.google/innovation-and-ai/technology/developers-tools/introducing-gemma-4-12b/); [Google QAT blog](https://blog.google/innovation-and-ai/technology/developers-tools/quantization-aware-training-gemma-4/); [Qwen3.8-27B card](https://huggingface.co/Qwen/Qwen3.8-27B)
- **Multimodal small models:** Gemma 4 E2B/E4B take text, image, video and audio, with CoVoST/FLEURS speech results on the model card — [Gemma 4 card](https://huggingface.co/google/gemma-4-E4B-it). Qwen3.5-4B scores MMMU-Pro 65.4% and 9B scores 69.2%, the leaders among sub-15B models per AA, vs. Ministral 3 8B at 46.0% — [Artificial Analysis](https://artificialanalysis.ai/articles/qwen3-5-small-models). LFM3-Audio-2B claims 6.2% English ASR WER and ~50 ms time-to-first-token (vendor) — [Liquid](https://www.liquid.ai/blog/lfm3)
- **Reasoning verbosity:** Qwen3.5 small models used 230–390M output tokens to run the AA Intelligence Index, vs 98M for Qwen3.5-27B. The 2B used nearly double GPT-5.2 Codex xhigh — [Artificial Analysis](https://artificialanalysis.ai/articles/qwen3-5-small-models). Unsloth recommends ~32K output tokens per query for Qwen3.5 thinking mode, up to 81,920 for hard problems — [Unsloth](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF)

### Inferences
- On a Pi 5, decode speed is bound by memory bandwidth. An Arm roofline example implies ~6 tok/s when ~2 GB of weights are read per token ([Arm learning path](https://learn.arm.com/learning-paths/cross-platform/llm-decode-roofline/how-decode-uses-memory/)). That makes small-active MoEs a strong fit for a 16 GB Pi: there is plenty of RAM to hold total parameters but little bandwidth per token. LFM2.5-8B-A1B (1.5B active) should decode at roughly 1–2B-dense speeds. gpt-oss-20b (3.6B active, MXFP4) should land around 4B-dense speeds. This is not verified on a Pi (see Gaps).
- At Pi decode speeds (~5–10 tok/s), always-on reasoning models are a serious latency problem: 2,000 thinking tokens at 5 tok/s takes about 7 minutes. Models that can switch reasoning off (Qwen3.5 `enable_thinking: False`, SmolLM3 `/no_think`, Gemma 4) or non-reasoning variants (Ministral 3 instruct, Granite) will usually feel better on device. LFM2.5-8B-A1B always reasons, which is a drawback on a Pi.
- Hybrid/SWA architectures make long contexts (32K–128K) feasible in 8–16 GB, for example for RAG over local documents. Context still costs prefill time, which is slow on Pi CPUs.
- Runtime fit matters: for Gemma 4 E-models on a Pi, LiteRT-LM used ~3× less peak RAM than llama.cpp/Ollama in Google's own test. A Pi-focused project should test both rather than assume llama.cpp is best for every model.

### Gaps
- No independent Pi 5 benchmark of any MoE (gpt-oss-20b, LFM2.5-8B-A1B, Gemma 4 26B-A4B, Qwen 35B-A3B) was found. SpecPicks teases a "30B MoE at 8 tok/s on a $305 16 GB board" (not a Pi, and unverified) — [SpecPicks](https://specpicks.com/reviews/raspberry-pi-5-local-llm-llama-cpp-tokens-per-second-2026)
- No Pi 5 CPU throughput numbers were found for Qwen3.5's Gated DeltaNet kernels in llama.cpp, or for Olmo Hybrid, whose GGUF/llama.cpp support was not verified.
- Quality numbers for Gemma 4 QAT vs PTQ were not given in text, and the "72% less VRAM" claim appears only in secondary sources.

---

## 3. Memory footprint at common quantizations, and mapping to 4/8/16 GB devices

### Takeaway
Rule of thumb from sourced file sizes: Q4_K_M ≈ 0.6–0.7 GB per billion parameters and Q8_0 ≈ 1.1 GB per billion, plus KV cache, runtime overhead and the OS. **4 GB boards:** ≤2B models (Qwen3.5-0.8B/2B, LFM3-1.7B ≈1 GB, Gemma 4 E2B via LiteRT ≈1.4 GB peak, Granite 4.0 Nano). Qwen3.5-4B Q4 (2.7 GB) is possible with a short context. **8 GB:** 3–4B at Q8 or 7–9B at Q4 (Qwen3.5-9B ≈6 GB at 4-bit; Gemma 4 E4B; SmolLM3; Ministral 3 8B; LFM2.5-8B-A1B). **16 GB:** gpt-oss-20b (11.6–13.8 GB), Gemma 4 12B, Ministral 3 14B. Gemma 4 26B-A4B fits only at Q3 (~13 GB). Qwen3.6-35B-A3B (Q4 ~21 GB), Muse Glimmer 30B (~18 GB 4-bit) and 27B dense Qwen models do not fit comfortably at Q4.

### Cited Findings
- Qwen3.5-4B GGUF (Unsloth): Q4_0 2.58 GB, Q4_K_M 2.74 GB, UD-Q4_K_XL 2.91 GB, Q5_K_M 3.14 GB, Q6_K 3.53 GB, Q8_0 4.48 GB, BF16 8.42 GB. Native context is 262K, and Unsloth advises keeping ≥128K to preserve thinking, which is impractical on a Pi — [Unsloth](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF)
- Approximate 4-bit needs: Qwen3.5-9B ~6 GB, 4B ~3 GB, 2B and 0.8B under 2 GB. No first-party Int4 releases for the small models — [Artificial Analysis](https://artificialanalysis.ai/articles/qwen3-5-small-models)
- gpt-oss-20b GGUF: Q4_K_M 11.6 GB, Q8_0 12.1 GB, F16 (MXFP4 upcast) 13.8 GB, "run within 16GB of memory" — [Unsloth](https://huggingface.co/unsloth/gpt-oss-20b-GGUF)
- Gemma 4 E2B on Pi 5 8 GB: LiteRT-LM QAT model file 2,468 MB with 1,432 MB peak RAM, 99 tok/s prefill and 9 tok/s decode. llama.cpp Q4_0 file 2,709 MB with 4,406 MB peak, 24–58 prefill and 4–7 decode (the article's two tables disagree, and a commenter says the "llama.cpp" numbers were actually Ollama) — [Raspberry Pi blog](https://raspberrypi.com/news/mastering-edge-ai-on-raspberry-pi-with-litert-and-gemma)
- Gemma 4 E2B mobile QAT format ≈1 GB — [Google QAT blog](https://blog.google/innovation-and-ai/technology/developers-tools/quantization-aware-training-gemma-4/)
- Gemma 4 12B runs on 16 GB laptops (VRAM or unified memory) — [Google](https://blog.google/innovation-and-ai/technology/developers-tools/introducing-gemma-4-12b/)
- Gemma 4 26B-A4B: Q4_K_M ~15.9–17.0 GB (sources differ) and Q3_K_M 13.02 GB. Unsloth says 18 GB for 4-bit including overhead. ~4 GB of KV cache at 16K context is estimated — [bartowski GGUF](https://huggingface.co/bartowski/google_gemma-4-26B-A4B-it-GGUF); [modelfit.io](https://modelfit.io/quant-compare/gemma4-26b-a4b/); [Unsloth docs](https://unsloth.ai/docs/models/gemma-4)
- Qwen3.6-35B-A3B: Q4_K_M ~21 GB, Q3_K_M ~15.8 GB with noticeably worse coding quality — [dev.to guide](https://dev.to/jovan_chan_9500711396d4e6/qwen-36-35b-a3b-for-local-ai-in-2026-the-24gb-vram-line-that-gets-you-120-toks-3l89)
- Muse Glimmer 30B: ~18 GB at 4-bit — [Artificial Analysis](https://artificialanalysis.ai/articles/muse-glimmer)
- LFM3-1.7B: ~1 GB at 4-bit, and 1.6 GB KV cache at 128K — [Liquid AI](https://www.liquid.ai/blog/lfm3)
- Measured Pi 5 16 GB (llama.cpp, Q4_K_M, 2K context, active cooling, published May 2026 and updated Sep 2026) peak memory and decode: Llama-3.2 1B 1.3 GB / 9.3 tok/s; Gemma-3 1B 1.4 GB / 10.1; Qwen-2.5 1.5B 1.7 GB / 7.9; Llama-3.2 3B 2.6 GB / 4.4; Phi-3 Mini 3.8B 3.0 GB / 5.6; Mistral-7B 5.1 GB / 2.0; Llama-3.1 8B 5.8 GB / 1.6. The author calls 7–8B "a batch tool, not an interactive one" and warns a 13B Q4_K_M risks OOM. Without active cooling the SoC throttles from 2.4 to 1.5 GHz within ~60–90 s (~25–35% slower decode) — [SpecPicks](https://specpicks.com/reviews/raspberry-pi-5-local-llm-llama-cpp-tokens-per-second-2026)
- Other Pi 5 reports vary: 1B–3.8B models at 7–18 tok/s at Q4_K_M ([localaimaster](https://localaimaster.com/blog/llm-raspberry-pi-5)), and Gemma 3 4B Q4_K_M via Ollama at ~8–11 tok/s ([dev.to](https://dev.to/kunal_d6a8fea2309e1571ee7/gemma-3-on-a-raspberry-pi-5-i-benchmarked-googles-open-model-on-a-80-computer-2026-3c0e)). The Gemma 3 4B figure conflicts with SpecPicks' 3B at 4.4 tok/s, which suggests large runtime and config variance.

### Inferences
- Approximate fit tables, derived from the file sizes above plus ~1–2 GB for OS and runtime plus KV cache (my estimates, not measured):
  - **4 GB Pi:** Qwen3.5-0.8B/2B (Q4–Q8), LFM3-1.7B, Gemma 4 E2B (LiteRT QAT), Granite 4.0 H-1B/350M, Qwen3.5-4B Q4_K_M with ≤8K context (tight).
  - **8 GB Pi:** Qwen3.5-4B Q8_0 (4.5 GB), Gemma 4 E4B Q4 (8B total parameters with PLE; mmap helps), SmolLM3-3B, Ministral 3 3B/8B Q4, Qwen3.5-9B Q4 (~6 GB, short context only), LFM2.5-8B-A1B Q4 (8.3B total, so roughly 5 GB, not verified).
  - **16 GB Pi:** gpt-oss-20b (11.6–13.8 GB, little room for context), Gemma 4 12B Q4/Q8, Ministral 3 14B Q4, Qwen3.5-9B Q8, Olmo 3 / Olmo Hybrid 7B Q8, Gemma 4 26B-A4B Q3 (~13 GB, borderline). Qwen3.6/3.8-27B and Muse Glimmer at Q4 (~16–18 GB) will not fit with an OS and context. Qwen3.6-35B-A3B needs Q3 or lower.
- Dense 7–9B models decode at ~1.5–2 tok/s on a Pi 5, which is too slow for interactive chat. That is why small-active MoEs (§2) and 1–4B dense models are the practical choice for interactive use. 16 GB of RAM mainly buys the option of an MoE or of bigger contexts, not a bigger dense model.

### Gaps
- No sourced GGUF sizes were collected for Gemma 4 E4B/12B, LFM2.5-8B-A1B, Ministral 3 or SmolLM3. The figures above are scaled estimates.
- No measured Pi 5 numbers were found for Qwen3.5 (any size), Gemma 4 E4B/12B, LFM3 or gpt-oss-20b.

---

## 4. Quality: capability gaps, strengths and weaknesses, contamination concerns

### Takeaway
Independent data (mostly Artificial Analysis) shows large 2026 gains at small sizes, led by Qwen3.5. **Qwen3.5-4B scores 27 and 9B scores 32** on the AA Intelligence Index, vs 18 for Qwen3 4B 2507, 30 for Gemma 4 31B and 38 for Qwen3.6-27B. That means a 2026 4–9B model now overlaps 2025's ~30B class on aggregate benchmarks. Real gaps remain, though: **factual recall and hallucination are poor** (Qwen3.5-4B/9B have 80–82% hallucination rates and ~13–15% accuracy on AA-Omniscience), long-context retrieval drops off sharply at small sizes, sub-2B models are weak, and agentic or tool-use scores scale steeply with size (Gemma 4 Tau2: E2B 24.5% → E4B 42.2% → 12B 69.0%). Most small-model numbers are vendor-reported, some are implausibly high (e.g., LFM3-1.7B "SWE-bench Verified 43.4"), and benchmark contamination is a documented 2026 concern.

### Cited Findings
**Independent aggregate scores (Artificial Analysis Intelligence Index)**
- Qwen3.5 reasoning variants: 9B = 32, 4B = 27, 2B = 16, 0.8B = 9. Predecessors: Qwen3 VL 8B 17, Qwen3 4B 2507 18, Qwen3 1.7B ~13, Qwen3 0.6B 6.5. Other sub-10B models: Falcon-H1R-7B 16, NVIDIA Nemotron Nano 9B V2 15 — [Artificial Analysis](https://artificialanalysis.ai/articles/qwen3-5-small-models)
- In the ~30B class: Qwen3.6 27B = 38, Muse Glimmer = 35, Gemma 4 31B = 30, Kimi K2.5 (1T) = 36, Llama 4 Maverick = 14 — [Artificial Analysis](https://artificialanalysis.ai/articles/muse-glimmer)
- Granite 4.0 350M scores 1 on the AA Intelligence Index (median 3 for comparable non-reasoning open models) — [Artificial Analysis](https://artificialanalysis.ai/models/granite-4-0-350m)

**Factual recall and hallucination (independent)**
- AA-Omniscience: Qwen3.5-9B scores −56 with an 82% hallucination rate and 14.7% accuracy; Qwen3.5-4B scores −57 with 80% and 12.8%. The gain over Qwen3 4B 2507 (84%, 12.7%) comes from fewer hallucinations, not more knowledge — [Artificial Analysis](https://artificialanalysis.ai/articles/qwen3-5-small-models)
- At ~30B: Muse Glimmer has an 82% hallucination rate vs 49% for Qwen3.6 27B. Gemma 4 31B is worse than Muse Glimmer on hallucination and agentic measures — [Artificial Analysis](https://artificialanalysis.ai/articles/muse-glimmer)

**Size-scaling within one family (Gemma 4 model card, vendor-reported; E2B / E4B / 12B / 26B-A4B / 31B)**
- MMLU-Pro 60.0 / 69.4 / 77.2 / 82.6 / 85.2; GPQA Diamond 43.4 / 58.6 / 78.8 / 82.3 / 84.3; LiveCodeBench v6 44.0 / 52.0 / 72.0 / 77.1 / 80.0; AIME 2026 37.5 / 42.5 / 77.5 / 88.3 / 89.2; Tau2 (agentic tool use) 24.5 / 42.2 / 69.0 / 68.2 / 76.9; MMMLU (multilingual) 67.4 / 76.6 / 83.4 / 86.3 / 88.4; MRCR v2 8-needle 128K (long-context) 19.1 / 25.4 / 43.4 / 44.1 / 66.4 — [Gemma 4 card](https://huggingface.co/google/gemma-4-E4B-it)

**Vendor claims for other small models (unverified)**
- LFM2.5-8B-A1B vs Qwen3.5-4B (Liquid's table): IFEval 91.84 vs 87.80; Tau² Telecom 88.07 vs 87.72; AIME25 42.53 vs 54.28; AA-Omniscience −24.70 vs −51.53. In the same table gpt-oss-20b scores IFBench 58.65 vs 56.47, and Gemma-4-26B-A4B scores Multi-IF 82.06 vs 79.93. Liquid says the model is not suited to heavy programming or knowledge-intensive QA without retrieval — [HF model card](https://huggingface.co/LiquidAI/LFM2.5-8B-A1B)
- LFM3-1.7B claims: average 49.37 vs 47.24 for Qwen3.5-9B; IFEval 96.66, BFCL V4 71.39, LiveCodeBench v6 73.46, SWE-bench Verified 43.40. It is weaker on RULER 128K (65.56 vs Qwen3.5-4B 84.63), and Liquid concedes it trails larger models on coding and knowledge — [Liquid AI](https://www.liquid.ai/blog/lfm3)
- Granite 4.0 H-1B: IFEval 78.5 vs Qwen3-1.7B 73.1; Granite-4.0-1B BFCLv3 54.8; >90% on SALAD/AttaQ safety (IBM figures via VentureBeat) — [VentureBeat](https://venturebeat.com/ai/ibms-open-source-granite-4-0-nano-ai-models-are-small-enough-to-run-locally). Model-card MMLU (5-shot): 350M 35.0, H-350M 36.2, 1B 59.4, H-1B 59.7. Base and instruct cards disagree — [HF](https://huggingface.co/ibm-granite/granite-4.0-h-350m)
- SmolLM3-3B thinking mode: AIME25 36.7%, LiveCodeBench 30.0%, GPQA Diamond 41.7%. Qwen3-4B generally scores higher — [HF blog](https://www.huggingface.co/blog/smollm3)
- Alibaba claims Qwen3.5-4B beats GPT-5-Nano and Gemini 2.5 Flash "across the board", and VentureBeat headlines that the 9B beats gpt-oss-120b (vendor framing). Alibaba also says the 4B/9B are relatively weaker at reasoning and coding — [VentureBeat](https://venturebeat.com/technology/alibabas-small-open-source-qwen3-5-9b-beats-openais-gpt-oss-120b-and-can-run); [search summary of Alibaba posts](https://gigazine.net/gsc_news/en/20260303-qwen-3-5-small)
- Qwen3.8-27B (vendor): SWE-bench Pro 61.7 vs Qwen3.6-27B 53.5; Terminal Bench 2.1 73.0 vs 63.4; GPQA 89.2 vs 87.8 — [HF model card](https://huggingface.co/Qwen/Qwen3.8-27B)

**Behavioral caveats**
- Qwen3.5 small models loop endlessly in reasoning mode without tuned sampling — [Heise](https://heise.de/-11210875) (via search summary). Unsloth recommends presence_penalty 1.5 to reduce repetition and warns that higher values cause language mixing — [Unsloth](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF)
- Muse Glimmer's GDPval-AA Elo of 953 is below the 1,000 human baseline, while Qwen3.6 27B scores 1141 — [Artificial Analysis](https://artificialanalysis.ai/articles/muse-glimmer)

**Contamination and benchmark skepticism**
- A Feb 2026 arXiv paper argues that "soft contamination" (semantic duplicates of benchmark items in training data) inflates scores and confounds recent benchmark gains — [arXiv 2602.12413](https://arxiv.org/abs/2602.12413)
- A Feb 2026 audit of 4,590 model-question pairs across 17 frontier models and 18 public benchmarks found widespread contamination and missing contamination disclosures. It recommends independent replication — [IT Brief](https://itbrief.com.au/story/language-model-benchmarks-widely-contaminated-study-finds)
- A May 2026 position paper argues for releasing benchmarks in forms that can't be learned during public release — [arXiv 2605.19999](https://arxiv.org/html/2605.19999v1)
- **[older]** 8–18% of HumanEval overlaps with common pretraining sets — [arXiv 2311.04850](https://arxiv.org/pdf/2311.04850)
- The Morph ranking says most of its figures are vendor-reported in each vendor's own harness — [Morph](https://www.morphllm.com/best-open-source-llm)

### Inferences
- **Capability tiers (synthesis):**
  - ~0.3–1B (Granite 350M, Qwen3.5-0.8B): routing, classification, simple extraction, short rewrites. Not dependable as a general assistant.
  - ~2–4B (Qwen3.5-2B/4B, Gemma 4 E2B/E4B, LFM3-1.7B, SmolLM3, Granite H-1B, Ministral 3 3B): usable chat, summarization, structured output and simple tool calling. Weak on multi-step agentic tasks, long-context retrieval and factual recall. Qwen3.5-4B looks strongest on aggregate independent scores.
  - ~7–14B dense (Qwen3.5-9B, Gemma 4 12B, Ministral 3 8B/14B, Olmo 3/Hybrid 7B, Phi-4 class): a clear jump in reasoning, coding and tool use (e.g., Gemma 4 Tau2 42% → 69% from E4B to 12B). On a Pi 5 these decode at only ~1.5–2 tok/s for 8B.
  - Small MoEs (LFM2.5-8B-A1B, gpt-oss-20b, Gemma 4 26B-A4B): near-7–14B quality per vendor tables, with the active-parameter cost of a 1.5–4B model. This is probably the best quality-per-tok/s trade on a 16 GB Pi.
- Factual recall is the weakest dimension at every small size and does not improve much generation over generation. A device that answers factual questions should rely on retrieval (local documents or a Wikipedia dump) rather than parametric knowledge.
- For non-English use: Gemma 4 (140+ languages, MMMLU 67–77 for E2B/E4B) and Qwen3.5 have the broadest language coverage. SmolLM3 covers six European languages and LFM2.5-8B-A1B covers 10.
- Treat single-vendor scores at 1–2B on hard agentic or coding benchmarks (e.g., LFM3-1.7B SWE-bench Verified 43.4) with strong skepticism until independent replication. A project should run its own small task-specific evaluation.

### Gaps
- No independent (AA, LMArena or Epoch) scores were found for Gemma 4 E2B/E4B/12B, LFM2.5-8B-A1B, LFM3, Ministral 3 or SmolLM3 at small sizes. Only Qwen3.5 Small and the ~30B class had AA coverage in the sources collected.
- No r/LocalLLaMA community evaluations were captured; the forum was not directly accessible in this research.
- No small-model-specific 2026 contamination audit was found.
- No sourced comparison of tool-calling reliability under quantization (Q4 vs Q8) for small models.

---

## 5. Licensing: what each license permits for a replicable, modifiable, fine-tunable open-source device

### Takeaway
The edge landscape became markedly more permissive in 2026. **Gemma 4 moved to Apache 2.0** (from the Gemma Terms of Use), **Meta's first Apache 2.0 model (Muse Glimmer)** appeared, and Qwen3.5 Small, Qwen3.6/3.8-27B, Ministral 3, Granite 4.0, gpt-oss and Olmo are all Apache 2.0, with Phi under MIT. The main non-permissive small models are **Llama 3.2** (community license with a 700M-MAU cap, "Built with Llama" attribution, a "Llama" name prefix on derivatives and an AUP) and **Liquid's LFM Open License v1.0** (free commercial use only below $10M annual revenue). Some larger Qwen3.8 models moved to a Qwen Community License. **Truly open (weights + data + training code):** AllenAI Olmo 3 / Olmo Hybrid and Hugging Face SmolLM3. Everything else is open-weight only.

### Cited Findings
- **Apache 2.0:** Gemma 4 (all sizes, including 12B) — [Google](https://blog.google/innovation-and-ai/technology/developers-tools/gemma-4/), [Google 12B](https://blog.google/innovation-and-ai/technology/developers-tools/introducing-gemma-4-12b/), [Gemma 4 card](https://huggingface.co/google/gemma-4-E4B-it). Qwen3.5 Small — [Artificial Analysis](https://artificialanalysis.ai/articles/qwen3-5-small-models). Qwen3.8-27B — [HF](https://huggingface.co/Qwen/Qwen3.8-27B). Qwen3.6-27B / 35B-A3B — [Morph](https://www.morphllm.com/best-open-source-llm). Ministral 3 (all nine models) — [Mistral](https://mistral.ai/news/mistral-3), [arXiv](https://arxiv.org/html/2601.08584v1). Granite 4.0 Nano — [HF blog](https://huggingface.co/blog/ibm-granite/granite-4-nano). gpt-oss-20b — [Unsloth/OpenAI](https://huggingface.co/unsloth/gpt-oss-20b-GGUF). Olmo 3 — [The Decoder](https://the-decoder.com/olmo-3-debuts-as-the-first-fully-open-thinking-model-with-step-by-step-logic-exposed-to-users/). Muse Glimmer — [Artificial Analysis](https://artificialanalysis.ai/articles/muse-glimmer). SmolLM3 (third-party listing; the HF blog does not state it) — [theresanaiforthat](https://theresanaiforthat.com/model/smollm3/)
- NVIDIA's NIM page for Ministral 14B adds the NVIDIA Community Model License for use through NVIDIA, which is a hosting-layer term on top of Apache 2.0 — [NVIDIA](https://docs.api.nvidia.com/nim/reference/mistralai-ministral-14b-instruct-2512)
- **Gemma 3 and earlier [older]** remain under the Gemma license — [Morph](https://www.morphllm.com/best-open-source-llm)
- **MIT:** the Phi series — [Wikipedia](https://en.wikipedia.org/wiki/Phi_(language_model)). DeepSeek-R1, whose license permits distillation — [Morph](https://www.morphllm.com/best-open-source-llm)
- **Llama 3.2 Community License [older]:** licensees with >700M monthly active users must request a separate license. Distributors must "prominently display 'Built with Llama'", include a notice file, and "include 'Llama' at the beginning of any such AI model name" for models trained or fine-tuned from Llama outputs or materials. They must follow the Acceptable Use Policy (incorporated by reference) and ship a copy of the agreement with redistributed materials — [Llama 3.2 license](https://dev.meta.ai/llama/llama3_2/license)
- **LFM Open License v1.0 (LFM2.5):** perpetual, royalty-free grants covering reproduction, derivatives, sublicensing and distribution. Commercial use by a legal entity with "annual revenue of 10 million United States dollars ($10,000,000) or more" is not licensed. Qualified non-profits are exempt for non-commercial or research use. Redistribution requires the license copy, change notices and retained NOTICE attributions. There is no acceptable-use clause. A patent-litigation termination clause and automatic termination on non-compliance apply — [LFM2.5-8B-A1B LICENSE](https://huggingface.co/LiquidAI/LFM2.5-8B-A1B/blob/main/LICENSE)
- **Qwen Community License 1.0** reportedly applies to Qwen3.8-Flash-Next, and a custom license to Qwen3.8-Max — [Morph](https://www.morphllm.com/best-open-source-llm)
- **NVIDIA Open Model Agreement** reportedly covers Nemotron 3 Nano Omni (commercial use allowed) — [TNW](https://thenextweb.com/news/nvidia-nemotron-nano-omni-multimodal-agent-edge). Nemotron 3 Ultra reportedly uses OpenMDW-1.1 — [Morph](https://www.morphllm.com/best-open-source-llm)
- **Fully open:** Olmo 3 releases data, code, weights and checkpoints across pretraining, mid-training, long-context and post-training ("model flow") — [Ai2 (via search summary)](https://allenai.org/blog/olmo3); [arXiv](https://arxiv.org/abs/2512.13961). Olmo Hybrid 7B is described by Ai2 as "fully open" — [Ai2](https://allenai.org/blog/olmohybrid). SmolLM3 releases its recipe, data mixtures, Nanotron configs, evaluation code, intermediate checkpoints and SmolTalk2 post-training data — [HF blog](https://www.huggingface.co/blog/smollm3); [European Open Source AI Index entry](https://osai-index.eu/model/smollm)
- AA rates Muse Glimmer's "Openness Index" at 44 (weights open, training data not), the same as DeepSeek V4 Flash and GLM-5.2 — [Artificial Analysis](https://artificialanalysis.ai/articles/muse-glimmer)

### Inferences
- **For an open-source device others can replicate, modify, fine-tune and redistribute** (including commercially), the cleanest defaults are Apache 2.0 or MIT models: Qwen3.5 Small, Gemma 4 E2B/E4B/12B, Ministral 3, Granite 4.0 Nano, gpt-oss-20b, SmolLM3, Olmo 3 / Olmo Hybrid and Phi. These allow bundling weights in a disk image, fine-tuning and publishing derivatives under any name, as long as the license and NOTICE are kept.
- Gemma 4's switch to Apache 2.0 removes the old Gemma-terms concern (a use policy that flowed down to derivatives). The project should pin Gemma 4, not Gemma 3/3n, if it wants Google models without custom terms.
- Llama 3.2 1B/3B remain usable for hobby or non-commercial devices. However, the "Llama" name-prefix rule for fine-tunes, the "Built with Llama" display requirement and the AUP flow-down make them a worse default for a remixable project, and the 2026 alternatives are stronger anyway.
- LFM2.5 is fine for individuals, non-profits and small companies. A project that wants unrestricted downstream commercial reuse (e.g., a company over $10M revenue building the device) cannot rely on it. LFM3's license must be checked before adopting it.
- Fine-tunes and distills inherit the base model's license (for example, DeepSeek-R1-Distill-Qwen inherits Qwen's license and R1-Distill-Llama inherits Llama's). Third-party "Qwen3.8-4B" distills should be checked individually.
- For an "open-source AI" claim in the OSI sense (data and code too), only Olmo 3 / Olmo Hybrid and SmolLM3 qualify among edge-size candidates. A project could offer one of these as the "fully reproducible" option alongside a stronger open-weight default such as Qwen3.5-4B or Gemma 4 E4B.

### Gaps
- Not verified: the LFM3 license text, the full Qwen Community License 1.0 terms, the BitNet b1.58 2B4T license, Granite's training-data openness, and the license and terms of Nemotron 3 Nano / Nano 4B.
- No direct check of whether the OSI or the European Open Source AI Index formally rates Gemma 4 or Qwen3.5 under the Open Source AI Definition.
- SmolLM3's Apache 2.0 license was confirmed only via a third-party directory. The Hugging Face model card was not fetched directly.
