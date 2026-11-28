# Customizing and Fine-Tuning Small Open-Weight LLMs for Pi-Class Devices (state as of late November 2026)

Scope note: covers customization and fine-tuning only (hardware specs, model selection and inference benchmarks are handled by other researchers). Source dates are given where known; anything before 2026 is flagged. Several "2026" figures come from third-party blogs and aggregators rather than vendor docs, and these are marked as such.

## 1. Customization without training: system prompts, on-device RAG, tool calling / MCP, grammar-constrained output

### Takeaway
On a Pi 5-class CPU, the no-training stack is the cheapest and most reproducible way to customize a model: system prompt, small embedding model + sqlite-vec for RAG, llama-server's OpenAI-style tool calling (`--jinja`), and GBNF / JSON-schema constrained decoding. The hard limit is **prefill speed**. Pi 5 prompt processing runs at roughly 100 tokens/s for 1-2B models, so every 1,000 tokens of retrieved context or system prompt adds about 10 s before the first output token. RAG on a Pi therefore has to be "small top-k, short chunks, cached static prefix." RAM is rarely the bottleneck for the embedding/vector side: EmbeddingGemma needs under 200 MB quantized.

### Cited Findings
**RAG components**
- EmbeddingGemma (Sept 2025, older source): 308M parameters, runs in under 200 MB of RAM when quantized, Matryoshka embeddings truncatable from 768 down to 128 dims, 100+ languages, under 15 ms for short inputs on EdgeTPU, trained with quantization-aware training, and the top-ranked open multilingual embedder under 500M params on MTEB at release — [InfoQ, Sept 2025](https://www.infoq.com/news/2025/09/embedding-gemma)
- A search-result summary of a TheNewStack report says Google released "EmbeddingGemma 2" in Oct 2026: 740M params, about 567 MB active RAM quantized on a Pixel phone. I did not verify this against a Google primary source, so treat it as unconfirmed — [The New Stack](https://thenewstack.io/google-embeddinggemma-multimodal-search/)
- Thoughtworks Technology Radar lists "on-device information retrieval" as a technique, pairing sqlite-vec (a SQLite extension for vector search inside the embedded DB) with EmbeddingGemma for local-first apps — [Thoughtworks Radar](https://www.thoughtworks.com/radar/techniques/on-device-information-retrieval)
- A hobbyist Pi 5 project did RAG over about 1,400 viticulture chunks in sqlite-vec with on-device all-MiniLM embeddings (no retrieval benchmarks reported) — [DEV Community](https://dev.to/ppais/i-taught-a-raspberry-pi-to-read-my-vines-with-gemma-4-206k)
- sqlite-vec on a Pi 5 with 18,000 paper embeddings used about 212 MB total RAM. The same author reports testing up to 1.2M 768-dim vectors (about 3.5 GB raw). Self-reported, no latency given — [DEV Community (motedb)](https://dev.to/motedb/run-a-vector-database-on-a-raspberry-pi-in-5-minutes-no-server-required-i7l)
- Sources conflict on sqlite-vec indexing. One tutorial claims HNSW support. The vectorlite author (older) says sqlite-vec "only supports brute force" and that vectorlite is 3x-100x faster at lower recall — [vectorlite news](https://1yefuwang1.github.io/vectorlite/markdown/news.html). Brute force is fine at hobby scale (tens of thousands of vectors).

**Prefill limits on Pi-class CPUs**
- llama.cpp on a Pi 5, TinyLlama-1.1B Q4_0: about 108 tok/s prompt processing vs 80 tok/s under Ollama — [DEV Community (baretensor)](https://dev.to/baretensor/llamacpp-vs-ollama-on-raspberry-pi-the-performance-trade-off-nobody-talks-about-4hg0)
- Raspberry Pi's own LiteRT-LM results for Gemma 4 E2B on a Pi 5 8 GB: 99 tok/s prefill, 9 tok/s decode — [Raspberry Pi News](https://raspberrypi.com/news/mastering-edge-ai-on-raspberry-pi-with-litert-and-gemma)
- Arm's learning path notes prefill is compute-bound and scales with cores (unlike decode). Its standard benchmark is pp512 — [Arm Learning Paths](https://learn.arm.com/learning-paths/cross-platform/llm-decode-roofline/threads-and-size/)
- An agent harness with an ~11,000-token system prompt (Claude Code) was reported as impractical on a Pi for this reason — [rdmueller blog](https://rdmueller.github.io/pages/blog/raspberry-pi-llm.html)

**Tool calling / MCP**
- llama-server supports OpenAI-style function calling with `--jinja` and a tool-aware chat template. Native handlers exist for Llama 3.1/3.2/3.3, Hermes 2/3, Qwen 2.5 (+Coder), Mistral Nemo, Functionary, FireFunction v2, Command R7B, GPT-OSS (Harmony) and others. Unrecognized templates fall back to a "Generic" format that uses more tokens. Parallel tool calls are off by default. Extreme KV-cache quantization (e.g. `-ctk q4_0`) "can substantially degrade tool-calling performance" — [llama.cpp function-calling docs](https://github.com/ggml-org/llama.cpp/blob/master/docs/function-calling.md)
- Google's FunctionGemma (Dec 2025): a 270M model based on Gemma 3, trained specifically for function calling and intended to be fine-tuned per app. The official guide fine-tunes it on the "Mobile Actions" dataset with TRL and converts to LiteRT-LM. Google lists deployment via llama.cpp, Ollama, MLX, vLLM and LM Studio — [Google AI docs](https://ai.google.dev/gemma/docs/mobile-actions?hl=en); [Google blog](https://blog.google/technology/developers/functiongemma/)
- Community gotcha: FunctionGemma was trained with a `developer` role, and using `system` reportedly makes it ignore tool definitions (single Medium post, unverified) — [Medium GDE post](https://medium.com/google-developer-experts/on-device-function-calling-with-functiongemma-39f7407e5d83)
- NVIDIA NeMo AutoModel has a FunctionGemma fine-tuning recipe on the xLAM function-calling dataset with optional LoRA. It describes the model as "text-only, function-oriented … best used after task-specific finetuning" — [NeMo AutoModel docs](https://docs.nvidia.com/nemo/automodel/latest/recipes-e2e-examples/function-calling)

**Grammar-constrained output**
- llama.cpp GBNF grammars work in llama-cli, llama-completion and llama-server (`--grammar` / `--grammar-file`, or the `grammar` body field). JSON Schema is accepted via `json_schema` (completion endpoints), `response_format` (`/chat/completions`) or `--json`/`-j` on the CLI. The schema constrains output but is not injected into the prompt, so describe the format in the prompt too. Limitations: unsupported features are skipped silently; nested and remote `$ref` are broken or unsupported; `minimum`/`maximum` only work for integers; there is no `uri`/`email` format; `patternProperties` is unsupported. There are "performance gotchas": write `x{0,N}` rather than `x? x? x?…` — [llama.cpp grammars README](https://github.com/ggml-org/llama.cpp/blob/master/grammars/README.md)

### Inferences
- At about 100 tok/s prefill, a 4k-token RAG prompt means roughly 40 s time-to-first-token on a Pi 5 with a 1-2B model, and the 11k-token agent prompt above means about 2 minutes. Practical RAG budgets on a Pi are probably 3-5 chunks of 200-300 tokens, plus a short system prompt reused via llama-server's prompt/prefix cache. The cache behavior is general llama.cpp knowledge; verify it with `llama-bench -p 4096 -n 0` on the target model.
- Embedding cost at query time is small: one short query through a 308M encoder. Indexing a large corpus on-device is slower, so many hobbyists will embed on a PC and copy the sqlite file to the Pi. The embedding model must be identical on both sides.
- Grammar/JSON constraints are the highest-leverage "free" reliability boost for small models (e.g., home-automation intents, structured extraction). They also remove the need to fine-tune just for output format.
- For tool calling with tiny models, a narrow per-app fine-tune (the FunctionGemma pattern) is the vendor-endorsed route. Generic MCP with dozens of tool schemas is likely too token-heavy for Pi prefill, since each tool schema lands in the prompt.

### Gaps
- No rigorous 2026 benchmark found of EmbeddingGemma or bge-small/nomic embedding throughput on a Pi 5 CPU, or of sqlite-vec query latency on a Pi.
- No measured Pi 5 llama.cpp prefill figures at 4k+ context. The 100 tok/s figures are for short prompts and will decline with length.
- No good data found on tool-calling accuracy of under-2B models via MCP on-device.
- EmbeddingGemma 2 details are unconfirmed (secondary source only).

## 2. Fine-tuning approaches (LoRA/QLoRA/DoRA/full; SFT vs DPO/ORPO/GRPO), memory, time and cost

### Takeaway
For 0.5-4B models, 16-bit LoRA is affordable: about 8 GB VRAM for 3B. A free Colab/Kaggle T4 (16 GB) or a $0.30-0.90/hr rented RTX 4090 covers SFT and even small-scale GRPO. 8B QLoRA fits in about 6 GB (floor) and 8B 16-bit LoRA needs about 22 GB. Full fine-tuning of anything above about 1B generally needs rented A100/H100-class GPUs. The typical hobby workflow is: SFT with LoRA on all linear layers (r=16-32, lr 2e-4, 1-3 epochs), optionally followed by DPO or GRPO at lr about 5e-6. A small run costs from $0 (free tier) to a few dollars.

### Cited Findings
**VRAM floors (Unsloth official requirements page, "absolute minimum")**

| Params | QLoRA 4-bit | LoRA 16-bit |
|---|---|---|
| 3B | 3.5 GB | 8 GB |
| 7B | 5 GB | 19 GB |
| 8B | 6 GB | 22 GB |
| 14B | 8.5 GB | 33 GB |
| 27B | 22 GB | 64 GB |
| 70B | 41 GB | 164 GB |

— [Unsloth Requirements](https://unsloth.ai/docs/get-started/fine-tuning-for-beginners/unsloth-requirements). Unsloth's guide also says its notebooks can run fine-tuning/RL with "just 3GB VRAM" for very small models — [Unsloth Fine-tuning Guide](https://unsloth.ai/docs/get-started/fine-tuning-llms-guide). One third-party write-up advises adding 30-40% headroom above these floors — [runaihome (third-party)](https://runaihome.com/blog/unsloth-local-ui-vram-home-lab-gpu-2026/)
- Context length dominates memory. A third-party benchmark found Unsloth reached about 78k context for Llama 3.1 8B QLoRA on a 24 GB card vs about 5.8k with Transformers + FA2 (rank 32, batch 1). This figure surfaced in a search summary of 2026 Unsloth guides; I did not verify which page originated it, so treat it as approximate — [Aquanode Unsloth guide (one of the summarized pages)](https://www.aquanode.io/blog/unsloth-guide)

**LoRA vs QLoRA, recommended hyperparameters (Unsloth LoRA hyperparameter guide)**
- 16-bit LoRA is "slightly faster and slightly more accurate" but uses about 4x more VRAM than QLoRA. QLoRA on attention + MLP layers ("QLoRA-All") performed best overall in their chart — [Unsloth LoRA Hyperparameters Guide](https://unsloth.ai/docs/get-started/fine-tuning-llms-guide/lora-hyperparameters-guide)
- Defaults: r = 16 or 32; alpha = r or 2r; target all of q/k/v/o/gate/up/down; lr 2e-4 for LoRA/QLoRA and 5e-6 for DPO/GRPO; 1-3 epochs (beyond 3 gives diminishing returns and risks overfitting); batch 2 x grad-accum 8 (effective 16); dropout 0; weight decay 0.01; warmup 5-10%. Train on responses only (input masking gives about +1% per the QLoRA paper, more for multi-turn). A training loss below 0.2 signals overfitting — [same](https://unsloth.ai/docs/get-started/fine-tuning-llms-guide/lora-hyperparameters-guide)
- Liquid AI's Unsloth guide for LFM2.5 recommends including MLP layers (gate/up/down_proj) as LoRA targets for smaller models — [Liquid AI docs – Unsloth](https://docs.liquid.ai/customization/finetuning-frameworks/unsloth)
- DoRA: supported in MLX-LM (`mlx_lm.lora` supports LoRA, QLoRA, DoRA and full fine-tuning; aggregator summary) — [beri.net mlx-lm docs summary](https://www.beri.net/learning/mlx-lm-docs). The Unsloth hyperparameter guide does not mention DoRA.

**Preference / RL tuning**
- TRL v1.0 (released Mar 31, 2026) is a "unified post-training stack" for SFT, reward modeling, DPO and GRPO, with a stability contract. ORPO and online-DPO variants moved to `trl.experimental`. It adds a CLI with YAML configs and asynchronous GRPO with vLLM rollout servers — [HF blog: TRL v1.0](https://huggingface.co/blog/trl-v1); [MarkTechPost, Apr 1 2026](https://www.marktechpost.com/2026/04/01/hugging-face-releases-trl-v1-0-a-unified-post-training-stack-for-sft-reward-modeling-dpo-and-grpo-workflows/). Later v1.2-v1.4 releases exist (dates not confirmed) — [HF activity page](https://huggingface.co/organizations/sb3/activity/all)
- Unsloth: "Qwen3-1.7B FP8 GRPO now works on just 5GB of VRAM". FP8 requires RTX 40/50-class GPUs, and free-Colab T4s don't support FP8. Unsloth's FP8 notebooks use a 24 GB L4 — [Unsloth FP8 RL docs](https://unsloth.ai/docs/get-started/reinforcement-learning-rl-guide/fp8-reinforcement-learning). Unsloth's GRPO tutorial lists a Qwen3 (4B) GRPO notebook for the free Colab T4 (16 GB) — [Unsloth GRPO tutorial](https://unsloth.ai/docs/get-started/reinforcement-learning-rl-guide/tutorial-train-your-own-reasoning-model-with-grpo). Older (early 2025) Qwen2.5-1.5B GRPO was advertised at about 5 GB — [Unsloth blog: R1 reasoning](https://unsloth.ai/blog/r1-reasoning)
- Liquid AI's LEAP fine-tuning guide covers SFT and DPO for LFM2 via Colab notebooks built with Unsloth and Axolotl. The Liquid cookbook has SFT/DPO notebooks (TRL, Unsloth, Axolotl) for LFM2 350M to 8B-A1B, plus GRPO, continued pre-training and VLM notebooks. The `leap-finetune` package does multi-GPU up to one 8-GPU node — [LEAP finetuning docs](https://docs.liquid.ai/leap/finetuning); [Liquid4All cookbook](https://github.com/Liquid4All/cookbook)

**Compute options and prices (Nov 2026; mostly third-party trackers, so verify on vendor pages)**
- RunPod pods: RTX 4090 about $0.34/hr Community and $0.89/hr Secure (checked Nov 19, 2026); A100 about $1.19 (PCIe) / $1.39 (SXM) Community; H100 about $1.99 (PCIe) / $2.69 (SXM) Community, $2.89-4.39 Secure. Secure-cloud figures conflict between sources — [adtestbench (Nov 2026)](https://adtestbench.com/tools/runpod/pricing/); [Layer3 Labs](https://www.layer3labs.io/guides/is-runpod-worth-it). Spot/marketplace 4090s on Vast.ai/RunPod were quoted at about $0.22-0.34/hr (Nov 18 scrape) — [AltStreet GPU comparison](https://altstreet.investments/tools/gpu/gpu-price-comparison)
- Modal: per-second billing; H100 $0.001097/s (about $3.95/hr), A10 $0.000306/s (about $1.10/hr). The Starter plan includes $30/month of free compute credit — [Modal pricing](https://modal.com/pricing); [Spheron summary](https://www.spheron.network/blog/modal-gpu-pricing-2026-per-second-billing/)
- Lambda H100: third-party figures vary ($2.86-3.78/hr); no official 2026 list found — [tech-insider](https://tech-insider.org/runpod-vs-lambda-vs-vast-ai-2026/); [buttondown EVAL #005](https://buttondown.com/ultradune/archive/eval-005-gpu-cloud-showdown-lambda-labs-vs)
- Kaggle: about 30 GPU-hours/week (reports range 30-41, and the quota floats); 2x T4 16 GB; 12-hour session limit; the quota counts wall-clock time, so idle sessions burn it. One source says the P100 option was retired Sept 15, 2026 (unconfirmed). Colab free publishes no fixed quota; users typically get a T4 — [gpuperhour](https://gpuperhour.com/blog/free-cloud-gpus-and-credits); [Awesome Free Compute 2026](https://amitpandeytiktok.github.io/awesome-free-compute-2026/compute.html)
- Hugging Face Jobs can run official TRL scripts (SFT/DPO/GRPO) on managed GPUs (e.g. `a10g-large` flavor) with outputs pushed to the Hub. Third-party claims of $0.40/hr (sub-1B) and $0.60/hr (1-3B) are unverified — [Unsloth: HF Jobs](https://unsloth.ai/docs/basics/inference-and-deployment/deploying-llms-with-hugging-face-jobs); [HF skills listing](https://skills.sh/huggingface/skills/hugging-face-model-trainer)
- Concrete small-model training-time datapoint (non-Unsloth; llama.cpp-based QVAC Fabric, Dec 2025): Qwen3-1.7B Q8, 8 epochs on a small dataset took 45 min on an RTX 4090, 1.7 h on an AMD 7900 XTX, 2.7 h on an Intel Arc A770 and 5.3 h on an Apple M3 Pro — [HF blog: QVAC Fabric](https://huggingface.co/blog/qvac/fabric-llm-finetune)

### Inferences
- Rough budget for a typical hobby SFT (1-3B model, 1-10k examples, LoRA 16-bit): fits a free T4 or a single 4090. Even several GPU-hours on a Community 4090 is about $1-3. This is extrapolated from the VRAM table and prices; no measured Unsloth tokens/sec for 1-3B was found.
- 1B is not in Unsloth's table. Interpolating, 1B LoRA 16-bit probably needs about 3-5 GB and QLoRA about 2-3 GB (unverified).
- Full fine-tuning: with AdamW in mixed precision, the standard rule of thumb is about 16 bytes/param plus activations. That means about 16 GB+ for 1B (feasible on a 24 GB card with care), about 50 GB+ for 3B (A100 80 GB / H100), and over 120 GB for 8B (multi-GPU). The rule of thumb is general knowledge, not from a cited 2026 source. For devices that will run the model at Q4 anyway, LoRA's quality gap vs full fine-tuning is usually not worth the cost.
- Preference tuning (DPO/ORPO) is cheap for small models but needs paired data. GRPO needs a verifiable reward (format checks, exact-match answers, JSON validity), which matches device-side tasks like structured output well.
- QLoRA is a memory tool, not a quality tool. For 0.5-4B models, VRAM is rarely binding, so 16-bit LoRA avoids an extra quantize/dequantize step before later GGUF quantization.

### Gaps
- No primary, 2026-dated measured throughput (tokens/s, wall-clock hours) for Unsloth/TRL SFT on 1B/3B/8B models on a T4 or 4090 was found. The MarkTechPost July 22, 2026 framework comparison (speed/VRAM/multi-GPU) returned HTTP 403 and could not be read — [MarkTechPost (inaccessible)](https://www.marktechpost.com/2026/07/22/unsloth-vs-axolotl-vs-trl-vs-llama-factory-a-fine-tuning-framework-comparison-on-speed-vram-and-multi-gpu/)
- No DoRA-vs-LoRA quality evidence specific to sub-4B models in 2026.
- Official HF Jobs, Lambda and Colab pricing pages were not retrieved directly.

## 3. Tooling as of 2026 (Unsloth, TRL/PEFT, Axolotl, torchtune, LLaMA-Factory, MLX-LM, vendor guides, no-code)

### Takeaway
In late 2026, Unsloth (now with the open-source "Studio" web UI) and TRL v1.0 are the default stack for single-GPU hobby fine-tuning. Axolotl (YAML configs, v0.16 in April 2026) suits reproducible config-driven runs. LLaMA-Factory's LLaMA Board is the most mature no-code GUI. MLX-LM is the Mac path. torchtune is effectively dead and should not be recommended. Vendors (Google, Liquid AI, NVIDIA) publish Colab notebooks that wrap these same libraries.

### Cited Findings
- **Unsloth Studio** (web UI) is documented on Unsloth's official requirements page. It runs on Windows 10/11 without WSL (NVIDIA), macOS 12+, and Linux. CPU-only Linux/macOS support covers Chat (GGUF) and "Data Recipes" only, and export on CPU is "coming very soon". The page says Studio training "currently works on NVIDIA, AMD, MLX, Intel devices". Unsloth Core supports NVIDIA CUDA capability 7.0+ (T4, V100, A100, H100, RTX 50, DGX Spark), with AMD/Intel via separate guides, but says Apple/MLX "is in the works", so the page is internally inconsistent about Mac training — [Unsloth Requirements](https://unsloth.ai/docs/get-started/fine-tuning-for-beginners/unsloth-requirements)
- A third-party blog reports "Unsloth Desktop" v0.1.800-beta (Aug 14, 2026), with first builds Aug 10-11, 2026, Apache-2.0, training LLMs/diffusion/TTS, GGUF/safetensors export, and inference on llama.cpp. This source also mentions model names I could not verify, so treat its details as low-confidence — [runaihome](https://runaihome.com/blog/unsloth-local-ui-vram-home-lab-gpu-2026/)
- **TRL v1.0** (Mar 31, 2026): stable API, CLI + YAML, SFT/RM/DPO/GRPO, experimental namespace for ORPO etc. — [HF blog](https://huggingface.co/blog/trl-v1)
- **Axolotl**: v0.16.0 (dated Apr 2, 2026 by a third-party summary) added async GRPO, v0.16.1 added Gemma 4 support, and v0.15 (Mar 2026) added MoE kernels and MoE expert quantization. The docs list Qwen3.5, Mistral Small 4 and GLM-4.x support as of Mar 2026 — [Axolotl docs](https://docs.axolotl.ai/); [Axolotl README](https://raw.githubusercontent.com/axolotl-ai-cloud/axolotl/main/README.md)
- **torchtune**: the README carries a notice that development wound down in 2025, linking issue #2883 "The future of torchtune". The last listed release is v0.6.1 (Apr 7, 2025), and downstream (pytorch/ao) docs are removing torchtune references — [torchtune README](https://raw.githubusercontent.com/meta-pytorch/torchtune/main/README.md); [Thoughtworks Radar](https://www.thoughtworks.com/en-th/radar/languages-and-frameworks/torchtune)
- **LLaMA-Factory**: "fine-tune 100+ LLMs with zero-code CLI and Web UI" (LLaMA Board, Gradio). NVIDIA published an official LLaMA-Factory playbook for DGX Spark (Feb 2026). Reviewers note users still must understand dataset JSON formats, hyperparameters and LoRA rank — [LLaMA-Factory README](https://raw.githubusercontent.com/hiyouga/LLaMA-Factory/HEAD/README.md); [Jenova guide 2026](https://www.jenova.ai/en/resources/llama-factory-complete-guide-to-llm-fine-tuning)
- **MLX-LM**: `mlx_lm.lora` supports LoRA (default), QLoRA on a pre-quantized base, DoRA and full fine-tuning. `mlx_lm.fuse` merges adapters. Training requires HF safetensors (GGUF cannot be trained). 16 GB+ unified memory is suggested (32 GB recommended for 7B), and a 7B QLoRA reportedly needs about 7 GB (aggregator and community guides) — [beri.net mlx-lm summary](https://www.beri.net/learning/mlx-lm-docs); [Mac playbooks](https://svah-x.github.io/mac-playbooks/playbooks/mlx-lora). The community `mlx-lm-lora` package extends MLX with more trainers — [mlx-lm-lora (GitHub)](https://github.com/Goekdeniz-Guelmez/mlx-lm-lora)
- **Vendor guides**: Liquid AI LEAP fine-tuning plus a cookbook covering SFT/DPO/GRPO for LFM2/LFM2.5 — [LEAP docs](https://docs.liquid.ai/leap/finetuning); [cookbook](https://github.com/Liquid4All/cookbook). Google's FunctionGemma 270M fine-tuning Colab (TRL → LiteRT-LM) — [Google AI docs](https://ai.google.dev/gemma/docs/mobile-actions?hl=en). NVIDIA Jetson AI Lab "Unsloth on Jetson" tutorial — [Jetson AI Lab](https://www.jetson-ai-lab.com/tutorials/unsloth-on-jetson). NVIDIA Unsloth playbook (RTX/DGX Spark) — [build.nvidia.com](https://build.nvidia.com/playbooks/unsloth)
- **Edge-first LoRA on llama.cpp**: Tether's QVAC Fabric (qvac-fabric-llm.cpp, Dec 2025, older) adds a full LoRA fine-tuning workflow to llama.cpp across Vulkan/Metal/OpenCL. It was tested on Gemma-1B, Qwen3-0.6B and TinyLlama-1.1B, and reports quality comparable to PyTorch/HF (biomedical accuracy 79-94% vs 78-86%) — [HF blog](https://huggingface.co/blog/qvac/fabric-llm-finetune)

### Inferences
- Recommended "default community stack" for reproducibility: Unsloth or plain TRL+PEFT (code in a public notebook or script), or Axolotl/TRL-CLI YAML (config-as-artifact). Prefer TRL's stable (non-experimental) trainers for anything you want others to re-run months later.
- No-code options (Unsloth Studio, LLaMA Board) lower the barrier but make exact replication harder unless the exported config is published.
- Because torchtune is unmaintained, older tutorials that use it (common in 2024-25 Llama 3.2 1B/3B guides) should be flagged as stale.

### Gaps
- Could not verify current status of HF AutoTrain, Transformer Lab or Kiln as no-code options (searches returned nothing authoritative).
- No official Apple or MLX-team 2026 benchmark of MLX fine-tuning speed was found.
- Unsloth Desktop details come from a single third-party source.

## 4. Pipeline from fine-tuned weights to the device (merge, GGUF, quantize, runtime LoRA, NPUs, pitfalls)

### Takeaway
The robust path is: train LoRA, then either (a) merge to 16-bit, `convert_hf_to_gguf.py`, then `llama-quantize` (Unsloth wraps all of this in `save_pretrained_gguf` / `push_to_hub_gguf`), or (b) convert the adapter alone with `convert_lora_to_gguf.py` and load it at runtime with `--lora` on the stock base GGUF. Most "it works in the notebook but produces garbage on the Pi" failures come from chat-template, EOS or BOS mismatches. NPUs are the weak link. RKLLM (Rockchip) converts HF checkpoints of supported architectures, so merged fine-tunes are the normal route. Hailo-10H officially allows only LoRA on Hailo-provided base models, and one community report shows a large on-device accuracy drop.

### Cited Findings
**Merge / GGUF / quantize**
- Unsloth: `model.save_pretrained_gguf(dir, tokenizer, quantization_method="q4_k_m" | "q8_0" | "f16" …)` and `push_to_hub_gguf`. The manual route is `save_pretrained_merged(..., save_method="merged_16bit")` followed by `python llama.cpp/convert_hf_to_gguf.py merged_model --outfile model-F16.gguf --outtype f16`. Supported methods include q8_0, q6_k, q5_k_m, q4_k_m, q4_0, q3_k_*, q2_k and iq2/iq3 variants — [Unsloth: Saving to GGUF](https://unsloth.ai/docs/basics/inference-and-deployment/saving-to-gguf)
- The Unsloth troubleshooting section, verbatim: "The most common cause of this error is using an incorrect chat template". "You must use the correct `eos token`. If not, you might get gibberish on longer generations". Also check for an extra or missing BOS token added by the inference engine — [same](https://unsloth.ai/docs/basics/inference-and-deployment/saving-to-gguf)

**Runtime LoRA in llama.cpp**
- `convert_lora_to_gguf.py` converts any PEFT LoRA adapter to GGUF so it can be loaded with the GGUF base model. The "GGUF-my-LoRA" HF Space does this in the browser — [HF blog: GGUF-my-LoRA](https://huggingface.co/blog/ngxson/gguf-my-lora); [llama.cpp discussion #10123](https://github.com/ggml-org/llama.cpp/discussions/10123)
- Flags: `--lora`, `--lora-scaled <file> <scale>`, multiple adapters stackable, `--lora-init-without-apply`. llama-server exposes `POST /lora-adapters` to hot-swap or scale adapters at runtime — [HF blog: GGUF-my-LoRA](https://huggingface.co/blog/ngxson/gguf-my-lora)
- Bug: for a Gemma2 adapter with `lm_head` among the target modules, the converter silently skipped `lm_head` — [llama.cpp issue #9065](https://github.com/ggml-org/llama.cpp/issues/9065)
- `export-lora` bakes adapters into a base GGUF. It checks adapter type and architecture match and requires merged adapters to share tensors — [Debian source: export-lora.cpp](https://sources.debian.org/src/llama.cpp/6641%2Bdfsg-1/tools/export-lora/export-lora.cpp)
- Ollama imports fine-tuned models via `FROM <safetensors dir>` (supported architectures) or `FROM ./model.gguf`. TEMPLATE uses Go template syntax that "may be model specific", so it must match the training template — [Ollama Modelfile docs](https://docs.ollama.com/modelfile)

**Quantization after fine-tuning**
- Q4 degradation is model- and task-dependent. In a 2026 study of domain-adapted Japanese small LMs, Qwen2.5-7B lost 0.28 points at Q4 (2.42 → 2.14) while Llama-3 models did not degrade — [arXiv 2603.18037](https://arxiv.org/pdf/2603.18037). A 2026 VLM study found Q4_K_M produced a bimodal, unstable score distribution unsuitable for production — [arXiv 2603.26770](https://arxiv.org/pdf/2603.26770)

**Rockchip RKLLM (RK3588 etc.)**
- Workflow: RKLLM-Toolkit on an x86 Linux PC converts a trained HF model (`export_rkllm.py`) to `.rkllm` (e.g. W8A8 for RK3588), and the board runs it via the RKLLM C API. The toolkit parses `chat_template` from `tokenizer_config.json` automatically — [Radxa RKLLM docs](https://docs.radxa.com/en/rock5/rock5b/app-development/rkllm_usage)
- The toolkit's HF loader exposes a LoRA parameter: `llm.load_huggingface(model=modelpath, model_lora=None, device='cpu')` — [Banana Pi docs](https://docs.banana-pi.org/en/BPI-M7/how-touse-llm)
- rknn-llm v1.3.1 (current README; undated) supports Qwen2/2.5/3/3.5, Gemma2/3/3n/4, LLaMA, TinyLLaMA, Phi-2/3, MiniCPM3/4, InternLM2, SmolLM3, DeepSeek-R1-Distill, RWKV7, LFM2.5-VL-450M and others, plus VLMs (vision encoder on RKNN, LLM on RKLLM). The README does not document LoRA — [rknn-llm README](https://github.com/airockchip/rknn-llm/blob/main/README.md)

**Hailo-10H (e.g., Raspberry Pi AI HAT+ 2)**
- Hailo staff, per a community thread: "it is not possible to compile your own LLM for Hailo, but Hailo does support LoRA" on supported models, compiled via the Dataflow Compiler (DFC) into a HEF. The AI Software Suite Docker has a LoRA tutorial (`hailo tutorial`) — [Hailo community](https://community.hailo.ai/t/is-there-a-documented-flow-for-compiling-a-custom-fine-tuned-llm-to-the-hailo-10h-llm-pipeline/19497); [Hailo blog](https://hailo.ai/blog/bringing-generative-ai-to-the-edge-llm-on-hailo-10h/); [Macnica trial](https://www.macnica.co.jp/en/business/semiconductor/articles/hailo/148158/)
- Field report (Sept 27, 2026): Pi 5 8 GB + AI HAT+ 2, DFC 5.3.0, Qwen2-1.5B-Instruct base, LoRA r=32/alpha=64 on MLP only, about 2,000 training examples, calibration set of 64. On 120 held-out prompts: base 74.2% on GPU vs 55.8% on Hailo; base+LoRA 100% on GPU vs **39.2% on Hailo**. The author's 4-bit simulation predicted about 83%, so quantization alone doesn't explain the drop. No staff answer at the time — [Hailo community #19798](https://community.hailo.ai/t/lora-hef-qwen2-1-5b-runs-on-hailo-10h-but-scores-below-the-base-model-100-on-gpu-39-on-device/19798)
- Community efforts conflict. hailo-10h-llm-compiler (MIT) claims an open DFC LLM flow, validated only on a 25M-param toy model — [GitHub](https://github.com/l-nmch/hailo-10h-llm-compiler). Another repo says custom LLM compilation is gated behind Hailo's partner programme in the public SDK — [hailo10h-fieldnotes](https://github.com/jaldertech/hailo10h-fieldnotes). VLM LoRA support was an open question as of the thread — [Hailo community #19801](https://community.hailo.ai/t/lora-for-qwen2-vl-2b-qwen3-vl-2b-on-hailo-10h-supported-logits-access-in-genai-vlm-api/19801)

### Inferences
- For CPU targets (Pi 5, generic SBCs), the runtime-LoRA route (one base GGUF, several small adapter GGUFs, hot-swapped through `/lora-adapters`) is attractive for communities: adapters are megabytes instead of gigabytes. The likely cost is some per-token compute overhead, so merging is preferable for maximum speed. This is general knowledge; no Pi measurement was found.
- Always evaluate the *quantized* artifact that ships, not the fp16 checkpoint. For ≤1B models consider Q8_0/Q6_K, since small models have less redundancy (inference, consistent with the cited model-dependent degradation).
- Publish the exact chat template (the Jinja in `tokenizer_config.json` is embedded in GGUF metadata by the converter) and test with llama-server `--jinja` to catch template drift.
- RKLLM: merging the LoRA into the base (PEFT `merge_and_unload`) and converting the merged HF checkpoint of a supported architecture is the low-risk path. Whether `model_lora` does an export-time merge or produces a runtime adapter is undocumented in the sources found.
- Hailo-10H is currently a poor target for community fine-tunes: you are restricted to Hailo-compiled base models, and LoRA accuracy on the device is unproven.

### Gaps
- The Ollama `ADAPTER` instruction (supported adapter formats/architectures) was not covered on the fetched docs page.
- No authoritative RKLLM LoRA documentation or 2026 changelog for runtime LoRA was found.
- No measured Pi 5 throughput penalty for runtime `--lora` vs merged weights.
- Hailo's answer to the LoRA accuracy-drop thread is unknown.

## 5. On-device fine-tuning on a Pi or Jetson Orin Nano: feasibility and 2025-2026 work

### Takeaway
On a Raspberry Pi 5 CPU, LLM fine-tuning is technically possible but practically marginal. llama.cpp's native finetune example needs about 24 GB for a 1B model at FP32, more than any Pi 5 has. Mobile-GPU LoRA via QVAC Fabric took 13-61 hours for a 1.7B model on a few hundred samples on phone GPUs that are stronger than the Pi's. The Jetson Orin Nano is the realistic edge-training device: NVIDIA's own 2026 Jetson AI Lab tutorial runs Unsloth 4-bit QLoRA of a 4B model on an Orin Nano (small demo scale). Recent edge-training papers mostly adapt small heads or CNNs, not LLMs.

### Cited Findings
- llama.cpp native training (examples/training): "Finetuning of Stories 260K and LLaMA 3.2 1b seems to work with 24 GB of memory". For CPU training, build without other backends. The tool runs forward+backward via `llama_opt_epoch` with AdamW (default) or a lower-memory SGD option, and outputs a GGUF LoRA loadable with `--lora` — [llama.cpp training README (mirror)](https://huggingface.co/datasets/echodict/llama.cpp/raw/main/examples/training/README.md); [semanticdiff commit (SGD option)](https://app.semanticdiff.com/gh/ggml-org/llama.cpp/commit/bc39aa67f96386046acbf9f8911bb1674b181d86). Older 2023-era CPU LoRA guide: [rentry cpu-lora](https://rentry.org/cpu-lora) (flag: old)
- QVAC Fabric (Dec 2025) LoRA training times for Qwen3-1.7B Q8, 8 epochs, small datasets (200 emails; 297 PubMedQA samples, about 18K tokens): Adreno 830 phone GPU 1h40m/epoch (13 h total); ARM Mali-G715 7h40m/epoch (61 h total); RTX 4090 45 min. An Adreno driver limit of 128 MiB per op forced tiling. Pi/Jetson not tested — [HF blog: QVAC Fabric](https://huggingface.co/blog/qvac/fabric-llm-finetune)
- NVIDIA Jetson AI Lab "Unsloth on Jetson" (2026, JetPack 7.2, Python 3.12): Qwen3.5-4B (VLM) 4-bit QLoRA on Jetson Orin Nano with r=8, alpha=8, seq len 512, batch 1 x grad-accum 4, 30 steps on 100 LaTeX-OCR samples, lr 2e-4, adamw_8bit, then export to Q4_K_M GGUF + mmproj and run with llama-cli. About 40 GB free NVMe is needed. No training time or peak memory reported. The tutorial itself says to use larger datasets and more steps for real work — [Jetson AI Lab](https://www.jetson-ai-lab.com/tutorials/unsloth-on-jetson)
- arXiv 2607.18101 (Jul 20, 2026), "Empowering On-Device Model Adaptation with an Edge AI Inference Accelerator": the INT8 frozen backbone runs on a Hailo-8L, and only an FP32 classification head is trained on the Pi 5 CPU. Up to 15.4x faster wall-clock training than the Pi 5 CPU baseline. Not LLMs — [arXiv](https://arxiv.org/abs/2607.18101)
- LoRA-Edge (arXiv 2511.03765, Nov 2025): tensor-train-assisted LoRA for **CNN** fine-tuning on Jetson Orin Nano. Within 4.7% of full fine-tuning while updating ≤1.49% of params, with 1.4-3.8x faster convergence — [arXiv](https://arxiv.org/abs/2511.03765)
- LiteVLA-Edge (arXiv 2603.03380, 2026) uses LoRA r=8, but training is off-device and deployment is on a Jetson AGX Orin — [arXiv](https://arxiv.org/html/2603.03380)
- Community: a Dec 2025 GitHub project covers Llama-3 8B QLoRA plus INT4 AWQ for TensorRT-LLM on an Orin Nano 8 GB (hobby write-up; on-device training measurements not reported) — [YeeDEA/jetson-orin-llm](https://github.com/YeeDEA/jetson-orin-llm). Jetson forums note Orin Nano fine-tuning scripts are model- and dataset-specific — [NVIDIA forum](https://forums.developer.nvidia.com/t/fine-tuning-with-nano-llms-in-jetson-container/291511)

### Inferences
- Pi 5 (8-16 GB, no usable CUDA-class GPU): tiny LoRA on a 0.25-0.6B model with a few hundred short samples via llama.cpp finetune is plausibly feasible overnight or over days. It is a demo, not a workflow. Off-device training on a free Colab T4 is faster by orders of magnitude. This is extrapolated from the 24 GB/1B figure and QVAC phone timings; no Pi LLM-training measurement was found.
- Orin Nano 8 GB: Unsloth QLoRA of 0.5-4B models at short sequence lengths (≤512) is officially demonstrated. Expect memory pressure (shared 8 GB CPU+GPU), so use NVMe swap and small batches. Useful for "personalize on the device, keep data local" demos.
- The realistic "on-device learning" pattern for 2026 hobbyists is RAG/memory (no gradient updates), or periodic off-device LoRA training with an adapter pushed back to the device.

### Gaps
- No 2025-2026 paper or report found with measured LoRA training of an LLM on a Raspberry Pi 5.
- No measured Orin Nano training time or peak memory for Unsloth QLoRA (the NVIDIA tutorial omits these).

## 6. Synthetic data, curation, distillation, and licensing caveats

### Takeaway
Small models gain most from narrow, high-quality task data, often a few hundred to a few thousand examples. Those are typically generated by a larger "teacher" model with pipeline tools (distilabel, Meta's synthetic-data-kit, NeMo Data Designer, Unsloth Studio "Data Recipes") and then human-curated. Licensing is the main trap. OpenAI's terms bar using outputs to build competing models. Older Gemma terms treat models trained on Gemma synthetic outputs as "Model Derivatives" bound by Gemma's use restrictions. Llama 3.1+ permits output use with attribution and naming rules. Gemma 4 (Apache 2.0, Apr 2026) and other Apache/MIT teachers are the cleanest choices.

### Cited Findings
**Tools**
- distilabel: a modular framework for instruction-tuning and preference datasets, often paired with Argilla for curation. Supports vLLM, Ollama, LiteLLM and TGI backends plus OpenAI/Anthropic/Mistral APIs — [synthetic data tools guide](https://tonyx1998.github.io/modern-ai-engineer-guide/docs/stack/synthetic-data-tools); [VIPS framework page](https://learn.engineering.vips.edu/frameworks/distilabel)
- Meta synthetic-data-kit: CLI toolkit (MIT) for QA pairs and reasoning traces for fine-tuning — [SourceForge mirror](https://sourceforge.net/projects/synthetic-data-kit.mirror/). Other options include Curator, Easy Dataset (document-to-fine-tuning-data) — [arXiv 2507.04009](https://arxiv.org/pdf/2507.04009) — and the ACL 2026 demo DataArc-SynData-Toolkit — [ACL Anthology 2026](https://aclanthology.org/2026.acl-demo.31.pdf)
- Unsloth Studio includes "Data Recipes" (runs even on CPU-only machines) — [Unsloth Requirements](https://unsloth.ai/docs/get-started/fine-tuning-for-beginners/unsloth-requirements)
- NVIDIA (Feb 5, 2026) "license-compliant synthetic data pipelines": uses NeMo Data Designer (`data-designer==0.4.0`) with OpenRouter "distillable endpoints" (`enforce_distillable_text`) to restrict generation to teacher models approved for distillation, e.g. Nemotron 3 Nano. Recommends versioned pipelines-as-code so datasets are "inspectable" — [NVIDIA Developer Blog](https://developer.nvidia.com/blog/how-to-build-license-compliant-synthetic-data-pipelines-for-ai-model-distillation)
- Small-dataset scale that works: QVAC used 200 synthetic emails (style transfer) and 297 PubMedQA samples (about 18K tokens) — [HF blog](https://huggingface.co/blog/qvac/fabric-llm-finetune). The Hailo field report used about 2,000 examples for a task LoRA reaching 100% on GPU — [Hailo community](https://community.hailo.ai/t/lora-hef-qwen2-1-5b-runs-on-hailo-10h-but-scores-below-the-base-model-100-on-gpu-39-on-device/19798). FunctionGemma's guide uses a purpose-built "Mobile Actions" dataset of tool definitions, system context and expected calls — [Google AI docs](https://ai.google.dev/gemma/docs/mobile-actions?hl=en)
- A keynote abstract claims distilled students "consistently match or exceed 70-120B parameter teachers while being 20-30x smaller" on narrow tasks (provisional) — [CEUR-WS keynote](https://ceur-ws.org/Vol-4200/keynote2.pdf)

**Licensing**
- OpenAI Terms of Use prohibit "Use Output to develop models that compete with OpenAI". The Business Terms carry a similar ban with narrow exceptions (e.g. non-distributed classifiers/embeddings) — [OpenAI Terms of Use](https://openai.com/policies/terms-of-use/); [OpenAI Business Terms](https://openai.com/policies/business-terms)
- Gemma Terms of Use (pre-Gemma 4; last modified Apr 1, 2026): "Model Derivatives" include any model created by "transferring patterns of the weights, parameters, operations, or Output of Gemma", explicitly including distillation via "synthetic data Outputs by Gemma". Use restrictions must be passed on in any distribution agreement. Plain Outputs are not themselves derivatives — [Gemma Terms](https://ai.google.dev/gemma/terms)
- Gemma 4 (Apr 2, 2026) is the first Gemma under OSI-approved Apache 2.0 — [Google Open Source Blog](https://opensource.googleblog.com/2026/03/gemma-4-expanding-the-gemmaverse-with-apache-20.html); [The Register](https://www.theregister.com/2026/04/02/googles_gemma_4_open_weights/)
- Llama: Llama 2 and 3 licenses barred using outputs to train other LLMs. Llama 3.1+ allows it with proper attribution. Llama 3 required "Llama 3" at the start of derivative model names — [Meta Llama FAQ](https://www.llama.com/faq/); [Simon Willison on Llama 3.1](https://simonwillison.net/2024/Jul/23/introducing-llama-31) (older, 2024)
- Liquid AI LFM Open License v1.0 (Apache-2.0-based): commercial rights end at ≥$10M annual revenue, and the license does not automatically cover downstream customers' commercial use. Nonprofits get research use. Docs updated Oct 15, 2026 — [Liquid AI model license docs](https://docs.liquid.ai/lfm/help/model-license); [LFM License](https://www.liquid.ai/lfm-license)

### Inferences
- For a community project that wants permissive redistribution, use an Apache-2.0/MIT student (e.g., Gemma 4, Qwen-family Apache releases) *and* an Apache/MIT or explicitly "distillable" teacher. Record the teacher model and version, the prompts, and the generation parameters in the dataset card. That makes the license chain auditable and lets others regenerate the data.
- Fine-tuning LFM2/LFM2.5 is fine for hobbyists and small companies, but the $10M threshold and downstream-customer clause matter if the device is ever sold commercially at scale.
- Synthetic data from closed APIs (OpenAI, and likely other frontier APIs with similar terms) is legally risky for publicly released fine-tunes. Not reviewed here: Anthropic and Google Gemini API terms, which I could not source in this pass.

### Gaps
- Did not retrieve the current Llama 3.1+/4 license text on naming ("Built with Llama", "Llama" prefix) or the Qwen 3.x license texts.
- Did not retrieve Anthropic or Gemini API terms on training competing models.
- No rigorous 2026 study on the minimum dataset size for sub-2B task fine-tunes.

## 7. Reproducibility: publishing datasets/configs, versioning, eval harnesses

### Takeaway
Reproducibility for a community fine-tune comes down to publishing four pinned artifacts on Hugging Face: (1) the dataset (plus its generation pipeline/config), (2) the training config (Axolotl or TRL-CLI YAML, or a notebook with pinned library versions), (3) the adapter and the exact GGUF quantizations that ship, and (4) an eval: a small task-specific lm-evaluation-harness YAML or lighteval task run against the quantized GGUF the device actually uses. Unsloth and HF tooling now push GGUFs and run training jobs directly against the Hub.

### Cited Findings
- lm-evaluation-harness (v0.4+): custom tasks are YAML files, with `!function` for Python helpers, fields like `dataset_path`, `doc_to_text`, `doc_to_target` and `metric_list`, and are loaded with `--include_path` without forking. The task guide notes YAMLs are meant to be shareable for reproducing eval setups — [lm-eval task guide](https://raw.githubusercontent.com/EleutherAI/lm-evaluation-harness/main/docs/task_guide.md); [new task guide](https://github.com/EleutherAI/lm-evaluation-harness/blob/big-refactor/docs/new_task_guide.md)
- lighteval: custom tasks are defined as `LightevalTaskConfig` in a Python file and passed with `--custom-tasks`. Newer versions prefer `lighteval eval` using inspect-ai as backend; the CLI has changed across versions, so pin it — [lighteval docs: custom task](https://huggingface.co/docs/lighteval/adding-a-custom-task)
- Small-model eval pitfall: letter-target MMLU ("A"/"B"/…) "gives generally random results on small/non instruction tuned models". FineWeb's lighteval tasks use full-answer-text targets instead — [FineWeb lighteval_tasks.py](https://huggingface.co/datasets/HuggingFaceFW/fineweb/blob/refs%2Fpr%2F61/lighteval_tasks.py)
- TRL v1.0's CLI and YAML config system and semantic-versioned stable API support config-as-artifact reproducibility — [HF blog: TRL v1.0](https://huggingface.co/blog/trl-v1)
- Unsloth `push_to_hub_gguf("user/repo", tokenizer, quantization_method="q4_k_m")` publishes ready-to-run GGUFs — [Unsloth: Saving to GGUF](https://unsloth.ai/docs/basics/inference-and-deployment/saving-to-gguf). HF Jobs runs TRL/Unsloth scripts on Hub-managed GPUs with results saved to the Hub — [Unsloth: HF Jobs](https://unsloth.ai/docs/basics/inference-and-deployment/deploying-llms-with-hugging-face-jobs)
- GGUF-my-LoRA (HF Space) lets anyone convert a published PEFT adapter to GGUF without local tooling — [HF blog](https://huggingface.co/blog/ngxson/gguf-my-lora)
- NVIDIA recommends synthetic-data pipelines defined as versioned code for inspectable, reproducible datasets — [NVIDIA Developer Blog](https://developer.nvidia.com/blog/how-to-build-license-compliant-synthetic-data-pipelines-for-ai-model-distillation)
- The Hailo report shows why on-device evaluation matters: the same adapter scored 100% on GPU and 39.2% on the NPU — [Hailo community](https://community.hailo.ai/t/lora-hef-qwen2-1-5b-runs-on-hailo-10h-but-scores-below-the-base-model-100-on-gpu-39-on-device/19798)

### Inferences
- Suggested replication checklist (synthesized, not from a single source):
  - Model card with base model plus exact revision hash, license chain, chat template and EOS/BOS settings.
  - Dataset card with provenance (teacher model/version, prompts, filters), and dataset version tags or commits.
  - Training YAML plus a `requirements.txt` or `uv.lock` pinning Unsloth/TRL/PEFT/transformers/torch, the seed and hardware.
  - Adapter (safetensors) plus merged GGUFs at each published quant level, and the llama.cpp commit/build used for conversion.
  - Eval YAML plus a 50-200-item held-out set, with scores reported for fp16 *and* each GGUF quant *and* on target hardware.
  - A `llama-bench` line (pp/tg tokens/s) on the Pi.
- Comparing the fp16 vs quantized score in the model card lets downstream users spot quantization regressions (cf. the model-dependent Q4 losses in section 4).
- For tiny models, prefer task-specific generative evals (exact-match JSON validity, tool-call correctness) over generic leaderboards, which are noisy at this scale.

### Gaps
- Found no 2026 community standard or template specifically for "edge fine-tune" model cards. Hugging Face model and dataset card guidance was not retrieved in this pass.
- No source found on reproducibility of GGUF quantization across llama.cpp versions (e.g., whether re-quantizing with a newer build changes outputs or scores).
