# Inference Software Stacks and Measured LLM Performance on Small, Low-Power Computers (state as of late November 2026)

Conventions used in these notes:
- "pp" means prompt processing (prefill) and "tg" means token generation (decode). TTFT means time to first token.
- "Vendor" marks numbers published by the company that sells the hardware or the model. "Independent" marks third-party measurements.
- Dates are given where the source states them. Undated sources are flagged.
- Several aggregator and SEO-style sites (for example specpicks.com, carthageelectronics.com) appeared in searches. Their numbers were often internally inconsistent and are not used here, except where they are explicitly flagged.

## 1. CPU inference runtimes: which ones builders actually use on a Pi in 2026, and how mature they are

### Takeaway
On a Raspberry Pi 5 the practical defaults in 2026 are still llama.cpp (llama-server / llama-bench) and Ollama, which wraps llama.cpp. Nearly every independent 2026 benchmark found uses one of the two. llama.cpp is consistently a little faster and much quicker to load models than Ollama on the same GGUF. The other runtimes (bitnet.cpp, ik_llama.cpp, ExecuTorch, MLC, ONNX Runtime GenAI, Vulkan on the Pi's VideoCore VII GPU) had little or no published, reproducible Pi 5 performance data in what I could find.

### Cited Findings
- **Jeff Geerling's ai-benchmarks repo** is the most-cited cross-platform table. Its small-system results are Ollama "eval rate" (decode) numbers gathered with his `obench.sh` script. The README also gives an example `llama-bench` command (`-p 512,4096 -pg 4096,128 -n 128 -r 2`) but publishes no pp numbers in the main tables. Quantization isn't stated per row (they are Ollama default tags). — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- **Ollama vs llama.cpp on identical GGUFs (Jetson Orin Nano 8GB, Sept 26 2026, Ollama 0.34.0 vs llama.cpp build 10706):**
  - Qwen3 1.7B: cold load 23.27 s (Ollama) vs 3.01 s (llama.cpp). Warm decode 34.16 vs 36.64 tok/s.
  - Qwen3 4B: cold load 39.52 s vs 5.52 s. Warm decode 16.33 vs 18.72 tok/s.
  - So llama.cpp was about 7-14% faster at decode and loaded about 7x faster. — [Turing Pi, Jetson Orin Nano 8GB LLM Benchmark](https://turingpi.com/jetson-orin-nano-8gb-llm-benchmark/)
- **Ollama vs llama.cpp on a Pi 5 4GB (TinyLlama 1.1B Q4_K_M, 100-token generation, 10 runs; undated, posted "Jun 7", year not shown):**
  - llama.cpp built with NEON: 8.2 ± 0.4 tok/s, 890 MB peak RAM, 2.9 s load.
  - Ollama default: 5.7 ± 0.3 tok/s, 1.1 GB, 5.4 s load.
  - Ollama with `OLLAMA_CONTEXT_LENGTH=512`: 7.2 ± 0.3 tok/s, 890 MB, 4.2 s load.
  - The author also claims a 2.5-hour, 12-step llama.cpp setup with a 45-minute compile. That seems implausibly long and should be treated with caution. — [Bare Tensor, DEV Community](https://dev.to/baretensor/llamacpp-vs-ollama-on-raspberry-pi-the-performance-trade-off-nobody-talks-about-4hg0)
- **Versions seen in 2026 Pi testing:** CNX Software's January 2026 AI HAT+ 2 review used Ollama 0.14.2 for the CPU baseline on Raspberry Pi OS Trixie 64-bit. — [CNX Software, Jan 20 2026](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- **Thread tuning on Pi 5 (llama.cpp, CPU):** In a MiniCPM5-2B vs Gemma 4 E2B test, the best pp512 came at 4 threads and the best tg128 at 2 threads. tg128 was 8.47 tok/s for MiniCPM5-2B and 7.24 tok/s for Gemma 4 E2B. Vulkan and KleidiAI were not tested. — [Mikagami Sakuya, note.com](https://note.com/sakuya_mikagami/n/na61e0c077d17?hl=en)
- **Vulkan on the Pi 5's GPU:** Jeff Geerling compiled llama.cpp with Vulkan on a Pi CM5, and the Pi's GPU showed up as a Vulkan device ("V3D 7.1.10.2", V3DV Mesa). His published numbers were for an external Nvidia GPU, not the Pi's own GPU. — [Jeff Geerling, "Nvidia Graphics Cards work on Pi 5 and Rockchip" (2025)](https://www.jeffgeerling.com/blog/2025/nvidia-graphics-cards-work-on-pi-5-and-rockchip/)
- **bitnet.cpp:**
  - Adafruit's guide says bitnet.cpp was tested successfully on Pi 4 and Pi 5 (8 GB) with BitNet-b1.58-2B-4T. It gives setup commands but no speed numbers. — [Adafruit Learn, Local LLMs on Raspberry Pi: BitNet](https://learn.adafruit.com/local-llms-on-raspberry-pi/bitnet)
  - A Pi 5 research write-up reports about 8 tok/s for BitNet models with a low memory footprint. That test ran through Ollama, not bitnet.cpp, and the model size isn't specified. Its authors conclude that llama.cpp gives better performance and configurability for sustained Pi 5 deployment. — [Stratosphere IPS, Research on LLM performance on the Raspberry Pi 5](https://stratospherelinuxips.readthedocs.io/en/develop/immune/research_rpi_llm_performance.html)
  - Microsoft's bitnet.cpp paper reports 1.37x to 5.07x speedups on ARM CPUs. These were measured on Apple M2-class hardware, not on a Pi. — [arXiv 2410.16144](https://arxiv.org/pdf/2410.16144)
- **rk-llama.cpp on RK3588** is a Rockchip-oriented llama.cpp fork. It was run on the A76 cores with flash attention and q8_0 KV cache. Its experimental RKNPU backend crashes on RESHAPE ops, so GGUF layers can't be offloaded to the NPU. — [sergiiob.dev, 14 Models Benchmarked on RK3588 (Apr 11 2026)](https://sergiiob.dev/posts/rk3588-ultimate-14-model-benchmark-cpu-npu/)
- **ik_llama.cpp** maintains a "Latest CPU performance comparison with llama.cpp" discussion. I did not find Pi 5-specific numbers in it. — [ik_llama.cpp Discussion #164](https://github.com/ikawrakow/ik_llama.cpp/discussions/164)

### Inferences
- For a Pi-based "box", the default stack is llama.cpp's `llama-server` (OpenAI-compatible API), or Ollama if easier model management matters more than about 10-30% of speed and multi-second load times. Ollama's default context allocation costs speed and RAM on a 4 GB Pi, and setting the context length explicitly recovers much of that.
- Since decode on these boards is memory-bandwidth bound, alternative CPU runtimes can't change decode by more than a modest margin on the same quantization. Gains would mostly come in prefill (via better matmul kernels such as KleidiAI or ik_llama.cpp's) or from lower bits per weight (BitNet, ~2.7-bpw quants).

### Gaps
- I found no 2026 measurement of llama.cpp's Vulkan backend on the Pi 5's VideoCore VII GPU versus its CPU. Anecdotally the iGPU is considered slower than the CPU for LLMs, but I have no source for that.
- I found no Pi 5 measurement isolating KleidiAI's effect (llama.cpp ships KleidiAI as an optional CPU path), and no Pi 5 numbers for ik_llama.cpp, ExecuTorch, MLC LLM, ONNX Runtime GenAI, or LM Studio's headless server (llmster).
- I found no bitnet.cpp tok/s figure on a Pi 5 that names the build and model.

## 2. NPU and accelerator stacks: RKLLM, Hailo GenAI and hailo-ollama, the NVIDIA Jetson stack, Qualcomm QNN/Genie. Setup effort and how locked-down the models are

### Takeaway
All the NPU stacks need models pre-converted into a vendor format (.rkllm, .hef, QNN/Genie binaries, TensorRT engines). Rockchip and Qualcomm conversion happens on an x86 host, and Hailo's zoo of supported LLMs is tiny. Jetson is the exception: it runs stock llama.cpp, Ollama and vLLM on CUDA with ordinary GGUF and Hugging Face models. Hailo-10H (AI HAT+ 2) is easy to install but limited to about five LLMs in hailo-ollama 5.1.1, and later zoo releases (5.3.0) have packaging bugs on the Pi. RKLLM works and is stable, but context is capped around 4K and you depend on community conversions (for example Qengineering). Qualcomm Genie on Radxa Dragon boards is still hobbyist-grade, with fixed small context windows.

### Cited Findings

**Rockchip RK3588 / RKLLM**
- The RKLLM Runtime loads models converted with RKLLM-Toolkit and runs them on the Rockchip NPU. — [T-Firefly-Dev/rknn-llm (mirror of airockchip/rknn-llm)](https://github.com/T-Firefly-Dev/rknn-llm)
- In a ~late-2026 test (KiwiPi 5, RK3588S, 8 GB, Ubuntu 24.04.3, kernel 6.1.141), the versions were RKLLM runtime 1.3.1 with RKNPU driver 0.9.8. The RKLLM models were Qengineering W8A8 conversions. The llama.cpp GGUFs were Q8_0, so "these are not identical tensors". — [KiwiPi, llama.cpp vs RKLLM](https://kiwipi.com/blog/llama-cpp-vs-rkllm/)
- **Limitations** reported by a builder (Radxa ROCK 5B+, 24 GB, Apr 2026):
  - RKLLM models max out at 4096 context. A setting of 8192 crashed at init.
  - The NPU only runs dedicated `.rkllm` models.
  - The NPU models used W8A8 quantization.
  - A Rust NPU bridge binary failed silently until `chmod +x` was applied.
  - Despite this, the author recommends "if a model exists in both GGUF and RKLLM format, always prefer the NPU version" and suggests Qwen3-1.7B on the NPU as the default. — [sergiiob.dev (Apr 11 2026)](https://sergiiob.dev/posts/rk3588-ultimate-14-model-benchmark-cpu-npu/)
- Community conversions are the main supply of NPU models, for example Qengineering's InternVL3.5-4B for the RK3588 NPU and Hugging Face uploads such as qwen3-0.6b-rkllm-rk3588. — [Qengineering/InternVL3.5-4B-NPU](https://github.com/Qengineering/InternVL3.5-4B-NPU); [anguoyang/qwen3-0.6b-rkllm-rk3588](https://huggingface.co/anguoyang/qwen3-0.6b-rkllm-rk3588)

**Hailo-10H / Raspberry Pi AI HAT+ 2**
- **Setup (CNX Software, Jan 2026):**
  1. Raspberry Pi OS Trixie 64-bit is required (Bookworm is not supported), plus an `rpi-eeprom-update` firmware update.
  2. Install `hailo-h10-all` via dkms and verify with `hailortcli fw-control identify`.
  3. Install the Hailo GenAI Model Zoo 5.1.1 .deb, which runs a `hailo-ollama` REST server on port 8000.
  4. Open WebUI has to run in Docker because of Hailo SDK Python version issues on Trixie.
  - Open WebUI's token and metrics functions didn't work, so the reviewer measured performance with `jq`. The `hailo-apps` install was slow and failed when the microSD card filled up.
  - The reviewer rated driver install as low difficulty and Open WebUI as medium-high. — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- **Supported models in hailo-ollama 5.1.1:** deepseek_r1_distill_qwen:1.5b, llama3.2:3b, qwen2.5-coder:1.5b, qwen2.5-instruct:1.5b, and qwen2:1.5b. Qwen2-VL-2B-Instruct is available as a VLM via hailo-apps. The five models take about 11 GB of blobs (1.6-3.2 GB each). — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- **State as of Nov 22-23 2026:** A builder still running HailoRT 5.1.1 and Model Zoo GenAI 5.1.1 reports five models, the largest being llama3.2:3b, with no Qwen3. A newer zoo reportedly includes Qwen3-4B-Instruct-2507, but users report it breaking against the 5.1.1 runtime, so the author stayed on 5.1.1. — [rs3390/pi5-hailo10h-llm-bench](https://github.com/rs3390/pi5-hailo10h-llm-bench)
- **Hailo Model Explorer** lists Qwen3-1.7B-Instruct for Hailo-10H, with hailo-ollama as an inference API, at TTFT 0.62 s and 4.72 tok/s (vendor). Qwen3-VL-2B-Instruct is also listed. — [Hailo Model Explorer: Qwen3 1.7B Instruct](https://hailo.ai/products/hailo-software/model-explorer/generative-ai/qwen3-1-7b-instruct/)
- **Lock-in and fragility (Hailo community forum, 2026):**
  - hailo-ollama only serves models returned by its `/hailo/v1/list` endpoint. Some models in the GenAI Zoo docs aren't returned there, and Hailo staff point users to the HailoRT API instead. — [Hailo community: hailo-ollama support for Model Explorer GenAI models](https://community.hailo.ai/t/hailo-ollama-support-for-model-explorer-genai-models/19275); [Hailo community: installing models not in /hailo/v1/list](https://community.hailo.ai/t/hailo-ollama-how-to-install-models-not-returned-by-hailo-v1-list/19241)
  - A bug report says `hailo-gen-ai-model-zoo_5.3.0_arm64.deb` cannot be installed on a Pi 5 with Hailo-10H because of incorrect package dependencies. — [Hailo community bug report](https://community.hailo.ai/t/bug-report-hailo-gen-ai-model-zoo-5-3-0-uninstallable-on-raspberry-pi-with-hailo-10h/19226)
  - One user reports that Qwen3-VL-2B fails with HAILO_INVALID_OPERATION on HailoRT 5.3.0 while Qwen2-VL works. This is a single report. — [Hailo community](https://community.hailo.ai/t/qwen3-vl-2b-instruct-hef-fails-with-hailo-invalid-operation-6-on-hailort-5-3-0-generate-impl-fails-despite-successful-model-load/19104)
  - Users are asking how to convert ONNX LLMs to HEF themselves and for embedding support in hailo-ollama. — [Hailo community](https://community.hailo.ai/t/hailo-10-ai-hat-2-converting-onnx-llms-to-hef-ollama-embedding-support/19368)
- **Hardware interaction:** The HAT occupies the Pi 5's single PCIe lane, so the CNX reviewer could not also use NVMe without an extra PCIe switch HAT. The HAT's own 8 GB of memory holds the model, so a Pi 5 2GB was enough for LLMs. — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)

**NVIDIA Jetson (Orin Nano 8GB / "Super")**
- **Stack in a Sept 2026 test:** Ubuntu 24.04.5, kernel 6.8.12-tegra, JetPack 7.2.1 / Jetson Linux R39.2.1, CUDA 13.2, power mode 25 W. Stock llama.cpp build 10706 (CUDA backend) and Ollama 0.34.0 run standard Q4_K_M GGUFs with full GPU offload. — [Turing Pi](https://turingpi.com/jetson-orin-nano-8gb-llm-benchmark/)
- **NVIDIA's Jetson AI Lab model pages** give per-model run commands and performance. For example, Qwen3 4B is listed at W4A16 with llama.cpp on Orin Nano 8GB, at 2K input and 128 output tokens. Only llama.cpp numbers appear for Orin Nano on that page. — [Jetson AI Lab: Qwen3 4B](https://www.jetson-ai-lab.com/models/qwen3-4b/); [Jetson AI Lab: Qwen3 8B](https://www.jetson-ai-lab.com/models/qwen3-8b/)
- **TensorRT Edge-LLM vs vLLM vs llama.cpp on Orin Nano Super (MAXN_SUPER), Cosmos-Reason2-2B VLM:** TRT Edge-LLM (W4A16) reached 60 tok/s, vLLM 56 tok/s, and llama.cpp (Q4_K_M) 38 tok/s, as medians of five runs. The author notes that NVIDIA's support matrix pairs this model with Thor, not Orin. This is an independent blog. — [Hokwang Choi, "Three runtimes, one 8 GB budget"](https://hokwangchoi.com/blog/vlm-benchmarks/)
- **MLC LLM is still used for Jetson benchmarking:** An academic paper used MLC LLM 0.1.3 on L4T R36.5.0, "following the benchmarking methodology of NVIDIA Jetson AI Lab". — [EdgeCIM, arXiv 2604.11512](https://arxiv.org/pdf/2604.11512)

**Qualcomm (Radxa Dragon Q6A / QCS6490)**
- **Llama 3.2 1B on the Hexagon NPU** runs through a persistent Genie server with an Ollama-compatible API, at about 12-13 tok/s. The context is fixed at 1024 tokens and output seems capped near 250 tokens. A later rebuild (Qwen 2.5 1.7B) ran at about half that speed. Community report. — [Radxa forum: Llama 3.2 1B on Dragon Q6A NPU](https://forum.radxa.com/t/finally-got-llama-3-2-1b-running-on-the-dragon-q6a-npu-armbian-ubuntu-24-04/31144)
- **Vulkan crashes and NPU setup trouble** on the Dragon Q6A are an open forum topic. — [Radxa forum](https://forum.radxa.com/t/vulkan-crashes-and-npu-setup-for-llm-inference-on-dragon-q6a-need-guidance/30264)
- **QCS6490 (RB3 Gen 2), Qwen3-0.6B w4a16, 512 context, Genie path:** 1,555 tok/s prefill and 24.6 tok/s decode. The author cautions these are per-graph profile numbers, not an end-to-end app benchmark, and that an export-script bug had to be fixed first. — [DEV Community, anguoyang](https://dev.to/anguoyang/the-export-script-was-the-bug-first-llm-numbers-on-qcs6490-qwen3-06b-1555-toks-prefill-5699); [RUBIK Pi community](https://community.rubikpi.ai/t/qwen3-0-6b-on-qcs6490-rb3-gen-2-first-measured-genai-numbers-1-555-tok-s-prefill-24-6-tok-s-decode/877)
- **Qwen3.5-0.8B via the QNN Execution Provider (not Genie)** on the Dragon Q6A: about 7.4-7.9 tok/s decode at 2K and 4K profiles. — [PrismPhi on Hugging Face](https://huggingface.co/PrismPhi/Qwen3.5-0.8B-Radxa-Dragon-Q6A-QCS6490-QNN-NPU)

### Inferences
- **Ease of setup, roughly easiest to hardest:**
  1. Jetson (stock llama.cpp or Ollama on CUDA, any GGUF).
  2. Hailo-10H (an apt install, but only a handful of models and version fragility).
  3. RKLLM (works, but needs a separate x86 conversion host or community models, and has a 4K context cap).
  4. Qualcomm Genie on SBCs (needs per-model export scripts, with fixed 512-1024 context graphs in community builds).
- **How locked-down the models are, roughly most to least:**
  1. Hailo (vendor-compiled HEFs only).
  2. Qualcomm (per-context-length compiled graphs).
  3. Rockchip (open toolkit, but it lags new architectures).
  4. Jetson (open).
- **A model-currency risk:** A device tied to an NPU stack may be stuck on 2024-2025-era models (Qwen2/2.5, Llama 3.2) while CPU and GPU users already run Qwen3.5, Gemma 4, LFM2.5 and others.

### Gaps
- I did not fetch the airockchip/rknn-llm README, so I couldn't verify the official RKLLM supported-model list or conversion steps (RKLLM-Toolkit is believed to run on an x86 Linux host and support w8a8 and w4a16 quantization, but that is not verified here). A search summary reported Rockchip's official table as giving Qwen3-0.6B about 32.9 tok/s decode (max clocks, 128 in / 64 out), versus about 17.8 tok/s from an independent RK3588S tester. I could not confirm that figure against the primary source.
- I found no published Hailo DFC or LLM compiler workflow that end users can use to bring their own LLM. Forum users are still asking for one.
- I found no Orin Nano text-LLM numbers for TensorRT Edge-LLM, only the VLM comparison above. I also found no current MLC tok/s table for Orin Nano Super.
- I found no Qualcomm Genie numbers for larger Qualcomm SBCs (for example a Radxa Dragon Q8B NPU run). Geerling lists the Dragon Q8B CPU only.

## 3. Measured tokens per second by device (1B, 3-4B, 7-8B, small MoE)

### Takeaway
On a Pi 5, CPU decode is about 9-12 tok/s at 1.5B, about 4.6-6.6 tok/s at 3B, about 4.3-5.7 tok/s at 4B, about 1.2 tok/s at 14B, and about 6-8 tok/s for Qwen3-30B-A3B at aggressive ~2.7-3.5-bpw quants on the 16GB model. Pi 5 prefill is only tens to low hundreds of tok/s. The AI HAT+ 2 (Hailo-10H) roughly halves decode (about 2.6 tok/s for Llama 3.2 3B) but speeds up TTFT on long prompts. On RK3588 the CPU decodes slightly faster than the NPU for small models, while the NPU gives faster first text on long inputs, runs much cooler, and leaves the CPU free. The Jetson Orin Nano 8GB at 25 W is in a different class: about 20-25 tok/s at 3-4B, about 12.6 tok/s at 8B, and about 350-1,400 tok/s prefill. An Intel N150 mini PC is about 2x a Pi 5 on decode, and an M4 Mac mini about 8.5x.

### Cited Findings

#### Raspberry Pi 5, CPU only
| Model / quant | Runtime | Metric | Result | Source |
|---|---|---|---|---|
| Llama 3.2 3B (Ollama default tag) | Ollama | decode | Pi 5 8GB 4.61 tok/s (13.9 W peak). Pi 5 16GB 4.88 tok/s (11.9 W). Pi 500+ 16GB 5.55 tok/s (13 W) | [Geerling ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks) |
| DeepSeek R1 14B | Ollama | decode | Pi 5 16GB 1.20 tok/s (13.0 W) | [Geerling ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks) |
| Llama 3.2 3B (~4-bit) | Ollama, Pi 5 8GB, Nov 23 2026 | decode / TTFT | 6.57 / 5.77 / 5.26 tok/s for one-line, paragraph and ~400-word prompts. TTFT 0.18 s, 0.66 s, 14.61 s (first run; repeat runs about 0.2 s because of prompt caching) | [rs3390 bench](https://github.com/rs3390/pi5-hailo10h-llm-bench) |
| Qwen3 4B | Ollama, Pi 5 8GB, Nov 22 2026 | decode | 4.3-5.7 tok/s | [rs3390 bench](https://github.com/rs3390/pi5-hailo10h-llm-bench) |
| DeepSeek-R1-Distill-Qwen 1.5B / Qwen2 1.5B / Qwen2.5 1.5B / Qwen2.5-Coder 1.5B / Llama 3.2 3B | Ollama 0.14.2, CM5 devkit (same BCM2712 SoC and LPDDR4X-4267), Jan 2026 | decode | 9.04 / 11.29 / 11.73 / 10.26 / 4.78 tok/s. Prompt eval for DeepSeek-R1 1.5B: 132.54 tok/s | [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/) |
| MiniCPM5-2B / Gemma 4 E2B | llama.cpp | tg128 | 8.47 / 7.24 tok/s | [note.com](https://note.com/sakuya_mikagami/n/na61e0c077d17?hl=en) |
| ~1.7B model, 4 threads (board may not be a Pi 5) | llama.cpp | pp512 / tg128 | 61.89 / 9.10 tok/s | [peppe8o](https://peppe8o.com/install-llama-cpp-raspberry-pi/) (via search snippet) |
| TinyLlama 1.1B Q4_K_M, Pi 5 4GB | llama.cpp / Ollama | decode | 8.2 / 5.7 tok/s (undated) | [DEV Community](https://dev.to/baretensor/llamacpp-vs-ollama-on-raspberry-pi-the-performance-trade-off-nobody-talks-about-4hg0) |

#### Raspberry Pi 5 16GB, small MoE (Qwen3-30B-A3B-Instruct-2507)
- **ByteShape (vendor of the quants), Jan 5 2026, llama.cpp, decode only, no pp or context stated:**
  - ByteShape quants from 2.66 bpw at 8.48 tok/s to 3.92 bpw at 5.30 tok/s. The highlighted Q3_K_S-2.70bpw runs at 8.03 tok/s with a quality score of 0.9418 relative to BF16.
  - Unsloth quants: Q2_K 7.40, Q3_K_S 6.98, Q3_K_M 6.29, IQ3_XXS 5.03 tok/s.
  - Models that don't fit in 16 GB were excluded. — [ByteShape blog](https://byteshape.com/blogs/Qwen3-30B-A3B-Instruct-2507/)
- **Independent checks:** A Geerling ai-benchmarks issue lists about 7.99 tok/s tg at 4 threads for the ByteShape quant and notes it barely fits in 16 GB with context. — [geerlingguy/ai-benchmarks Issue #47](https://github.com/geerlingguy/ai-benchmarks/issues/47)
- A Hacker News user running llama.cpp with IQ3_S reports 6-7 tok/s generation and 10-11 tok/s prompt processing. — [HN thread](https://hono-hacker-news.deno.dev/item?id=46518573) (via search summary)
- **Four Pi 5s (cluster):** distributed-llama reached 15.14 tok/s decode on Qwen3-30B-A3B (vanilla distributed-llama 13.15 tok/s). llama.cpp RPC degraded badly across nodes. — [LinuxGizmos](https://linuxgizmos.com/raspberry-pi-5-cluster-runs-qwen3-30b-a3b-at-15-tokens-s-on-cpu/); [HN 45148237](https://news.ycombinator.com/item?id=45148237)

#### Raspberry Pi 5 + AI HAT+ 2 (Hailo-10H)
- **CNX, Jan 2026, hailo-ollama 5.1.1 (rates from `total_duration`, so they include prompt eval):** DeepSeek-R1-Distill-Qwen 1.5B 6.72 tok/s, Qwen2 1.5B 5.89, Qwen2.5-Instruct 1.5B 6.74, Qwen2.5-Coder 1.5B 8.06, Llama 3.2 3B 2.60. All were slower than the CPU numbers in the table above. — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- **Independent, Nov 23 2026, HailoRT 5.1.1, Llama 3.2 3B, temperature 0, 200 max tokens:**
  - HAT decode was 2.65-2.66 tok/s, versus 5.26-6.57 tok/s on the CPU.
  - HAT TTFT was 1.06 s (one line), 1.09 s (paragraph) and 6.12 s (~400-word prompt), versus 0.18 / 0.66 / 14.61 s on the CPU.
  - CPU load during HAT inference was 0.1-0.4%, versus 100% for CPU inference.
  - The author calculates that the CPU catches up after about 45 output tokens even on the long prompt.
  - HAT outputs at temperature 0 varied in length from day to day. — [rs3390 bench](https://github.com/rs3390/pi5-hailo10h-llm-bench)
- **Vendor (Raspberry Pi article, as cited by the rs3390 bench and a search summary):** for Qwen2.5 1.5B with a 96-token prompt, TTFT was 2,039 ms on the CPU vs 320 ms on the Hailo-10H. — [rs3390 bench](https://github.com/rs3390/pi5-hailo10h-llm-bench)
- **Vendor (Hailo):** Qwen3-1.7B-Instruct at 4.72 tok/s and TTFT 0.62 s. — [Hailo Model Explorer](https://hailo.ai/products/hailo-software/model-explorer/generative-ai/qwen3-1-7b-instruct/)
- **Power:** DeepSeek-R1 1.5B drew 7.2-7.6 W on a Pi 5 2GB + HAT, vs 10.2-10.6 W on the CM5 CPU. — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- **Rejected claims:** some sites claim 30-50 tok/s for 1B or 18-22 tok/s for 3B on the HAT. I found no vendor or independent source supporting them, and they conflict with every measurement above. — [summary of search results incl. specpicks](https://specpicks.com/reviews/hailo-10h-raspberry-pi-5-on-device-llm-tokens-2026)

#### RK3588 boards (CPU vs NPU)
- **KiwiPi 5 (RK3588S, 8 GB), ~Oct 2026, RKLLM 1.3.1 W8A8 vs llama.cpp Q8_0, 128 output tokens, median of 3:**

  | Model | Input | CPU first text | CPU decode | NPU first text | NPU decode |
  |---|---|---|---|---|---|
  | Qwen3.5-0.8B | short | 0.29 s | 22.09 tok/s | 0.40 s | 15.95 tok/s |
  | Qwen3.5-0.8B | long | 4.65 s | 21.16 tok/s | 4.26 s | 14.97 tok/s |
  | Qwen3.5-2B | short | 0.65 s | 10.76 tok/s | 0.50 s | 9.17 tok/s |
  | Qwen3.5-2B | medium | 3.52 s | 10.69 tok/s | 2.15 s | 9.02 tok/s |
  | Qwen3.5-2B | long | 9.76 s | 10.42 tok/s | 5.20 s | 8.84 tok/s |

  The CPU decoded faster. The NPU returned first text sooner on longer inputs. Token counts for "short", "medium" and "long" aren't given, and context was 2048-4096. — [KiwiPi](https://kiwipi.com/blog/llama-cpp-vs-rkllm/)
- **Qwen3.5-4B on the RK3588S NPU:** median 4.30 tok/s on short inputs. — [KiwiPi, Qwen3.5-4B NPU test](https://kiwipi.com/blog/qwen3-5-4b/) (via search summary)
- **ROCK 5B+ (24 GB), Apr 2026, end-to-end "t/s" including the full pipeline (not pure decode):**
  - NPU W8A8: Qwen2.5-3B 1.5 t/s (44.8 s wall) and Qwen3-1.7B 2.2 t/s.
  - CPU: Qwen2.5-3B-Instruct 2.7 t/s (87.0 s wall), Qwen3-4B 2.0, LFM2.5-1.2B 9.6, Qwen3.5-2B 5.8, GLM-4.7-REAP-23B 5.7 t/s.
  - Gemma-4-26B-A4B ran on CPU (179 s wall), but its t/s isn't stated.
  - Generation time for Qwen2.5-3B was 20.5 s on the NPU vs 44.4 s on the CPU. — [sergiiob.dev](https://sergiiob.dev/posts/rk3588-ultimate-14-model-benchmark-cpu-npu/)
- **Unverified:** one search summary mentions qwen3-1.7b-w8a8 at about 8.95 tok/s with a 512-token input, and Qwen3-2B at 11.5 tok/s on the NPU. The metric labels weren't clear. — [hanmonic/rk3588-npu-llm-benchmarks](https://github.com/hanmonic/rk3588-npu-llm-benchmarks)

#### Jetson Orin Nano 8GB at 25 W (the "Super" power mode)
- **Turing Pi, Sept 26 2026:** JetPack 7.2.1, llama.cpp b10706 CUDA, all models Q4_K_M, 4K context, FP16 KV, flash attention, 5 reps.

  | Model | pp512 (tok/s) | tg128 (tok/s) | Max filled context | Prefill / decode at that context |
  |---|---|---|---|---|
  | Qwen3 1.7B | 1,408 | 39.42 | 32K | 787 / 13.21 |
  | Gemma 4 E2B | 927 | 26.67 | 32K | 594 / 21.70 |
  | Llama 3.2 3B | 814 | 25.24 | 32K | 438 / 11.23 |
  | Ministral 3 3B | 767 | 23.27 | 32K | 437 / 11.20 |
  | Phi-4-mini | 705 | 19.43 | 16K | 504 / 12.55 |
  | Qwen3 4B | 610 | 19.53 | 16K | 436 / 12.03 |
  | Qwen3 8B | 356 | 12.64 | 8K | 321 / 10.50 |

  - For Qwen3 8B at 4K, request-level TTFT was 2.03 s with full offload. Partial offload (24/37 layers) cut decode to 5.85 tok/s. — [Turing Pi](https://turingpi.com/jetson-orin-nano-8gb-llm-benchmark/)
- **Jetson AI Lab (NVIDIA), llama.cpp on Orin Nano 8GB, 2K input / 128 output, W4A16:** Qwen3 4B at 12.4 tok/s and Qwen3 8B at 7.3 tok/s. These are lower than Turing Pi's tg128, probably because of the 2K input or a different power mode, but the page doesn't state JetPack version or power mode. — [Jetson AI Lab Qwen3 4B](https://www.jetson-ai-lab.com/models/qwen3-4b/); [Jetson AI Lab Qwen3 8B](https://www.jetson-ai-lab.com/models/qwen3-8b/)
- **Power modes:** across eight tiny LLMs (llama.cpp), 25 W beat 15 W by about 43% on tok/s and edged out MAXN on tokens per joule. LFM2.5-1.2B led its group at 54.1 tok/s at 25 W. — [yuvrajsingh.io, Jetson Orin Nano Super LLM Benchmark](https://yuvrajsingh.io/posts/jetson-nano-super-benchmark-non-reasoning/) (via search summary)
- **Older vendor claim (Dec 2024 NVIDIA Super launch, via a secondary site):** Llama 3.2 3B at about 43 tok/s and Llama 3.1 8B at about 19 tok/s decode in Super mode, 1.3-1.6x the original mode. — [eiatech.ma summary](https://eiatech.ma/blog/nvidia-jetson-edge-ai-hardware-benchmark)

#### Comparison machines (Geerling ai-benchmarks, Ollama decode, peak W)
- **Llama 3.2 3B:**
  - GMKtec G3 Plus (Intel N150, 16 GB) CPU: 9.06 tok/s at 26.4 W.
  - M4 Mac mini (10-core, 32 GB) GPU: 41.31 tok/s at 30.1 W.
  - Radxa Dragon Q8B CPU: 12.30 tok/s at 24.3 W.
  - Minisforum MS-R1 CPU: 12.12 tok/s at 35 W.
  - Framework 13 (Ryzen AI 5 340) CPU: 23.81 tok/s at 51.1 W.
  - Pi 5 16GB: 4.88 tok/s at 11.9 W. — [Geerling ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- **DeepSeek R1 14B:** N150 2.13 tok/s, Radxa Orion O6 16GB CPU 4.33, Pi 5 16GB 1.20. — [Geerling ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- **gpt-oss-20b:** the only small-CPU row is a MetaComputing Framework 13 mainboard at 8.52 tok/s (27 W). There are no Pi, N100/N150 or Jetson rows. — [Geerling ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- **For scale, an x86 desktop on Qwen3-30B-A3B (ByteShape, vendor):** Intel i7 with 64 GB at 17-28 tok/s across ~2.7-4.7-bpw quants, versus 5.3-8.5 tok/s on the Pi 5 16GB. — [ByteShape](https://byteshape.com/blogs/Qwen3-30B-A3B-Instruct-2507/)

### Inferences
- **Efficiency, computed from Geerling's peak-watt figures for Llama 3.2 3B:** Pi 5 16GB about 0.41 tok/s per W, N150 about 0.34, M4 Mac mini about 1.37. The Pi is power-frugal but not more efficient than an N150 per token, and the Mac mini is about 3x more efficient.
- **Decode tracks memory bandwidth.** The Pi 5 and Hailo-10H both use LPDDR4X-4267 (CNX notes this). Jetson's LPDDR5 runs at a much higher bandwidth and gets about 4-5x the Pi's decode on 3B models. Qwen3-30B-A3B is the standout "big model on a Pi" option because only about 3B parameters are active per token.
- **On the Pi 5, a dense 3-4B model sits right at the edge of comfortable reading speed** (about 4.5-6.5 tok/s). A 1-2B model (about 8-12 tok/s) is the comfortable tier for chat. 7-8B dense models were rarely benchmarked on the Pi 5 in 2026. Geerling's 14B result of 1.2 tok/s implies roughly 2-2.5 tok/s for 8B at Q4, which is my estimate, not a measurement.

### Gaps
- I found no 2026 independent Pi 5 measurement of an 8B dense model (Llama 3.1 8B or Qwen3 8B) with separate pp and tg.
- I found no Pi 5 or N100 measurement of gpt-oss-20b. Its MXFP4 GGUF is about 12-13 GB, so it may fit a 16GB Pi, but I have no numbers.
- I found no Mac mini or N100 pp (prefill) numbers in the sources I fetched.
- I found no RK3588 NPU numbers for 7-8B models in 2026.

## 4. Interactive thresholds, TTFT with long prompts or RAG context, and how prefill limits these devices

### Takeaway
Prefill, not decode, is the dominant UX problem on CPU-only Pi-class boards. A ~400-word prompt took 14.6 s to the first token for Llama 3.2 3B on a Pi 5 CPU. Pi 5 prefill is roughly 35-130 tok/s for 1.5-3B models and about 10 tok/s for Qwen3-30B-A3B, so a 2K-token RAG context or system prompt costs tens of seconds to minutes. NPUs (Hailo-10H, RK3588) mainly help here: they cut long-prompt TTFT by roughly 2x, but often at the cost of slower decode. Jetson's 350-1,400 tok/s prefill keeps TTFT to a few seconds even at 4-8K. Prompt caching of a fixed system prompt (llama.cpp or Ollama KV reuse) is the most important mitigation on CPU boards.

### Cited Findings
- **Pi 5 CPU, Llama 3.2 3B (Ollama):** TTFT was 0.18 s for a one-line prompt, 0.66 s for a paragraph, and 14.61 s for a ~400-word prompt. A repeat of the same long prompt reached the first token in about 0.2 s because of caching. The Hailo-10H showed no such caching and took 6.12 s on the long prompt. — [rs3390 bench](https://github.com/rs3390/pi5-hailo10h-llm-bench)
- **Pi 5 CPU prompt eval for DeepSeek-R1 1.5B was 132.54 tok/s** (CM5 devkit, Ollama 0.14.2). The CNX reviewer could not measure TTFT on the HAT with Hailo's tools. — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- **Raspberry Pi frames TTFT as the AI HAT+ 2's main benefit** (Eben Upton). For Qwen2.5 1.5B with a 96-token prompt, Raspberry Pi gives 2,039 ms TTFT on the CPU vs 320 ms on the HAT (vendor). — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/); [rs3390 bench](https://github.com/rs3390/pi5-hailo10h-llm-bench)
- **Qwen3-30B-A3B on a Pi 5 16GB:** prompt processing of about 10-11 tok/s (IQ3_S, llama.cpp; user report). — [HN thread](https://hono-hacker-news.deno.dev/item?id=46518573)
- **RK3588S, Qwen3.5-2B on a long input:** first text in 9.76 s on the CPU vs 5.20 s on the NPU. — [KiwiPi](https://kiwipi.com/blog/llama-cpp-vs-rkllm/)
- **Jetson Orin Nano 25 W, prefill when the context window is completely filled:** Qwen3 4B prefilled 16K tokens at 436 tok/s, and Qwen3 8B prefilled 8K at 321 tok/s. Decode also drops at long context, for example Qwen3 1.7B falls from 39.4 to 13.2 tok/s at 32K. — [Turing Pi](https://turingpi.com/jetson-orin-nano-8gb-llm-benchmark/)
- **Qualcomm QCS6490 NPU:** 1,555 tok/s prefill for Qwen3-0.6B (per-graph profile). — [DEV Community](https://dev.to/anguoyang/the-export-script-was-the-bug-first-llm-numbers-on-qcs6490-qwen3-06b-1555-toks-prefill-5699)

### Inferences
- **Worked TTFT examples, computed from the cited rates:**
  - A 2,000-token RAG prompt on a Pi 5 CPU with a 3B model at about 35-50 tok/s prefill takes about 40-60 s. The ~35 tok/s figure is implied by 14.6 s for a ~400-word, ~500-token prompt.
  - The same prompt with Qwen3-30B-A3B at about 10 tok/s takes about 3+ minutes.
  - On a Jetson Orin Nano with Qwen3 4B at about 610 tok/s it takes about 3.3 s.
  - These are rough estimates, not measured end-to-end tests.
- **Reading-speed threshold (general knowledge, not from a fetched source):** human silent reading runs about 200-300 words per minute, which is about 4-7 tok/s. So about 5 tok/s feels usable, and about 10+ tok/s feels fluid.
  - By that yardstick, Pi 5 CPU 3-4B models (4.5-6.5 tok/s) are borderline, 1-2B models are fine, and the Hailo HAT's 2.6 tok/s on 3B is below reading speed.
  - For voice, the bar is different: TTS can start on the first sentence, so TTFT plus the first ~15-20 tokens matters more than sustained tok/s.
- **Design implication for a Pi box:** keep the system prompt short and fixed so the prompt cache can be reused. Keep RAG chunks small (a few hundred tokens). Prefer small models for retrieval-heavy flows, or use an NPU or Jetson where long context is required.

### Gaps
- I found no rigorous 2026 Pi 5 pp512 / pp4096 table for standard models (for example Llama 3.2 3B Q4_K_M with llama-bench). Geerling's repo shows the command, but its published tables are decode-only.
- I found no user-perception study specific to edge devices. The 5-10 tok/s threshold above is general knowledge, not sourced here.

## 5. Thermal throttling, cooling, storage, and memory headroom

### Takeaway
Sustained LLM inference pins all four Pi 5 cores at 100%. Active cooling is effectively mandatory: throttling starts at about 80-85°C, and passive setups reportedly throttle within minutes. On RK3588, CPU inference hit an 85°C thermal guard in half of the runs while the NPU ran at about 60°C. On Jetson, memory, not compute, is the limit: KV cache at 16-32K context, not model size, is what causes out-of-memory failures on 8 GB. NVMe is recommended over microSD. On the Pi, the AI HAT+ 2 takes the PCIe lane and blocks NVMe unless you add a PCIe switch.

### Cited Findings
- **Pi 5 throttling and cooling (blogs and reviews, numbers vary):**
  - The Pi 5 begins throttling between 80°C and 85°C.
  - The Official Active Cooler held sustained 100% multi-core llama.cpp-style load to about 62-65°C in one review.
  - Another test found 54.9°C with the Active Cooler vs 84.5°C without it after stress.
  - One test reports passive cooling throttled within 4 minutes, with steady-state throughput down about 35%.
  - These figures come from a search summary that combines several pages, and I did not verify each against its specific page. — [Raspberry Pi, Heating and cooling Raspberry Pi 5](https://www.raspberrypi.com/news/heating-and-cooling-raspberry-pi-5/); [DEV Community, Pi 5 thermal showdown](https://dev.to/mahinshanazeer/raspberry-pi-5-thermal-showdown-active-cooler-vs-passive-cooling-2e2i); [Singularity Moments, Active Cooler review](https://singularitymoments.com/content/keeping-the-pi-5-chill-the-raspberry-pi-active-cooler-reviewed-for-local-ai-enthusiasts/); [SitePoint, LLMs on Raspberry Pi edge](https://www.sitepoint.com/llms-raspberry-pi-edge/)
- **CPU load:** during Pi 5 CPU inference, CPU load is 100%. With the Hailo-10H it is 0.1-0.4%, which frees the CPU for STT, TTS and the app. — [rs3390 bench](https://github.com/rs3390/pi5-hailo10h-llm-bench)
- **The AI HAT+ 2 needs its included heatsink attached.** CNX reported no temperatures. — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- **RK3588S with heatsink and fan:** CPU inference peaked at 77.6°C, and only 5 of 10 requests completed because a thermal guard stopped inference at 85°C in any zone. NPU inference peaked at 60-61°C and completed 10 of 10. Peak RSS for the 2B model was 4,249 MiB (CPU) vs 2,260 MiB (NPU). — [KiwiPi](https://kiwipi.com/blog/llama-cpp-vs-rkllm/)
- **Jetson Orin Nano 8GB at 25 W:**
  - Peak GPU/TJ temperature was 85.9°C, and there was no sustained-throttling study. The baseline had about 6.07 GB of MemAvailable.
  - Phi-4-mini and Qwen3 4B ran out of CUDA memory at 32K context while allocating FP16 KV buffers of 4,096 MiB and 4,608 MiB.
  - The Qwen3 8B 16K test was stopped by the article's safety rule (MemAvailable below 512 MiB).
  - KV cache for Qwen3 8B is about 144 KiB per token: 576 MiB at 4K and 4,608 MiB at 32K. — [Turing Pi](https://turingpi.com/jetson-orin-nano-8gb-llm-benchmark/)
- **Pi 5 16GB:** the ByteShape Qwen3-30B-A3B quant "barely fits, with context". — [geerlingguy/ai-benchmarks Issue #47](https://github.com/geerlingguy/ai-benchmarks/issues/47)
- **Storage:**
  - Guides recommend NVMe over microSD. One reports 6-12 s Ollama model loads from NVMe. I found no controlled microSD vs NVMe comparison. — [SitePoint](https://www.sitepoint.com/llms-raspberry-pi-edge/); [localaimaster](https://localaimaster.com/blog/llm-raspberry-pi-5) (via search summary)
  - The Hailo GenAI zoo's five models need about 11 GB. CNX recommends a 64 GB microSD after a 32 GB card filled up, and NVMe isn't available with the HAT without a PCIe switch HAT. — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
  - On Jetson, Ollama's cold load was 23-40 s vs 3-5.5 s for llama.cpp on the same files and storage. Runtime choice affects load time as much as storage does. — [Turing Pi](https://turingpi.com/jetson-orin-nano-8gb-llm-benchmark/)

### Inferences
- For a Pi box: budget an Official Active Cooler or similar. Use NVMe if no HAT is fitted (or a PCIe switch if both are needed). On a 16 GB Pi, leave several GB free for KV cache and the voice stack, because a 30B-A3B quant consumes almost all of it.
- On 8 GB Jetsons and Pis, KV cache quantization (q8_0) and capping context (for example 4-8K) are the main levers for keeping headroom.

### Gaps
- I found no controlled measurement of model load time from microSD vs NVMe on a Pi 5 with llama.cpp.
- I found no long-duration (30+ minute) sustained-throughput soak test on a Pi 5 or Orin Nano for LLM decode in 2026.

## 6. Voice pipeline components on Pi-class devices (STT, TTS, wake word) and their latency

### Takeaway
On a Pi 5, Moonshine's streaming models are the lowest-latency published STT option, at about 237 ms for Tiny and 527 ms for Small (vendor-published). Whisper variants take seconds: whisper.cpp tiny.en is about 1.2 s for a 3 s command, and faster-whisper Tiny and Small are about 5.9 s and 10.4 s in Moonshine's comparison. Piper is the practical real-time TTS. Kokoro sounds better but reportedly runs at about 0.5x real time on a Pi 5. Reported end-to-end voice round trips are about 1.5-2.5 s with tiny models and about 3-5 s with a 3B LLM, and the LLM stage dominates.

### Cited Findings
- **Moonshine Pi 5 latencies (published by Moonshine, cited in a third-party explainer):** Tiny Streaming 237 ms, Small Streaming 527 ms, Medium Streaming 802 ms. In the same comparison, Whisper Small is about 10.4 s and Whisper Tiny about 5.9 s on the Pi. — [note.com explainer on Moonshine Voice](https://note.com/kazu_t/n/n30d7faff8934?hl=en)
- A builder's GitHub issue notes that those Whisper numbers came from faster-whisper, not whisper.cpp. It also says there are no first-party whisper.cpp Pi 5 numbers and that whisper.cpp lacks a true streaming model. — [Jairik/clanka-bot Issue #2](https://github.com/Jairik/clanka-bot/issues/2)
- **whisper.cpp tiny.en on a Pi 5:** about 1.2 s to transcribe a 3-second command (8-bit quant). The same guide reports a full round trip of about 1.5-2.5 s. — [aiagentskit](https://aiagentskit.com/blog/run-ai-models-raspberry-pi/)
- A different guide reports about 3 s for 5 s of audio with tiny, about 2 s for Piper to speak a 10-word sentence, and about 10 s end to end. — [tech.raatools.net](https://tech.raatools.net/voice-assistant-on-raspberry-pi)
- A paper on an embedded LLM voice assistant (tiny-en whisper.cpp) reports a full pipeline under one second, with whisper.cpp taking the largest share of energy. — [ResearchGate, Embedded Deployment of an LLM-Based Voice Assistant](https://www.researchgate.net/publication/400985047_Embedded_Deployment_of_an_LLM-Based_Voice_Assistant)
- **Piper is described as real-time on a Pi 5.** — [PromptQuorum, Local Voice Assistant 2026](https://www.promptquorum.com/power-local-llm/build-local-voice-assistant-2026)
- **Kokoro runs at about 0.5x real time on a Pi 5.** — [devhandbook.io, Self-Hosted Voice AI guide (Aug 13 2026)](https://devhandbook.io/blog/2026-08-13-self-hosted-voice-ai-guide/)
- Picovoice's 2026 on-device TTS benchmark shows Kokoro with roughly twice Piper's first-audio latency. Hardware isn't clearly stated in the excerpt. — [Picovoice on-device TTS benchmark](https://picovoice.ai/blog/on-device-tts/)
- **Whisper + 3B LLM + Piper with Home Assistant on a Pi 5:** about 3-5 s round trip. — [Jake Groszewski blog](https://www.jakegroszewski.com/theblog/voice-assistant-whisper-piper-local-llm-home-assistant/)

### Inferences
- **A responsive Pi 5 voice box:** Moonshine Tiny or Small streaming for STT (sub-second), a 1-2B LLM on CPU (TTFT under 1 s on short prompts, about 9-12 tok/s), and Piper streaming sentence by sentence. Kokoro would roughly double the TTS stage.
- **CPU contention matters:** STT, LLM and TTS all compete for four A76 cores. An accelerator that offloads the LLM (Hailo-10H, RK3588 NPU) can make the whole pipeline feel better even when its raw decode is slower, because the CPU stays free for STT and TTS. The rs3390 bench measured CPU load of 0.1-0.4% with the HAT.

### Gaps
- I found no sourced 2026 latency numbers for wake-word engines (openWakeWord, Porcupine, microWakeWord) on a Pi 5.
- I found no Hailo-10H or RK3588 NPU numbers for Whisper. Hailo lists "text and speech models" in a forum thread, but I did not get numbers.
- Most voice figures come from blogs and guides, not controlled benchmarks. I found no independent head-to-head of Moonshine vs whisper.cpp on a Pi 5.

## 7. Speculative decoding, KV cache quantization, and other tricks that measurably help

### Takeaway
The best-evidenced tricks on these devices are:
- low-bpw quants of MoE models (about 2.7-3.5 bpw Qwen3-30B-A3B reaching 6-8 tok/s on a Pi 5 16GB)
- choosing llama.cpp over Ollama, or at least setting Ollama's context length
- prompt caching for fixed system prompts (14.6 s down to about 0.2 s TTFT)
- KV cache quantization and a context cap for memory headroom
- tuning thread count (2 threads was best for decode in one Pi 5 test)
- running Jetsons at 25 W

I found no measured speculative-decoding speedup on a Pi 5, RK3588 or Orin Nano.

### Cited Findings
- **Low-bpw MoE quants:** on a Pi 5 16GB, Qwen3-30B-A3B goes from 8.48 tok/s at 2.66 bpw to 5.30 tok/s at 3.92 bpw (ByteShape quants). Quality relative to BF16 rises from 0.928 to 0.989 (vendor's own metric). — [ByteShape](https://byteshape.com/blogs/Qwen3-30B-A3B-Instruct-2507/)
- **Prompt caching:** on a Pi 5, Llama 3.2 3B long-prompt TTFT drops from 14.61 s to about 0.2 s on a repeat run (Ollama cache). — [rs3390 bench](https://github.com/rs3390/pi5-hailo10h-llm-bench)
- **Context length setting in Ollama:** on a Pi 5 4GB, `OLLAMA_CONTEXT_LENGTH=512` raised decode from 5.7 to 7.2 tok/s (+26%) and cut RAM from 1.1 GB to 890 MB (undated). — [DEV Community](https://dev.to/baretensor/llamacpp-vs-ollama-on-raspberry-pi-the-performance-trade-off-nobody-talks-about-4hg0)
- **KV cache q8_0 with flash attention** was used for rk-llama.cpp CPU runs on RK3588. — [sergiiob.dev](https://sergiiob.dev/posts/rk3588-ultimate-14-model-benchmark-cpu-npu/)
- On Orin Nano 8GB, FP16 KV buffers of 4.0-4.6 GB caused out-of-memory errors at 32K for 4B models. — [Turing Pi](https://turingpi.com/jetson-orin-nano-8gb-llm-benchmark/)
- **Threads:** on a Pi 5 with llama.cpp, the best tg128 came at 2 threads and the best pp512 at 4 threads. — [note.com](https://note.com/sakuya_mikagami/n/na61e0c077d17?hl=en)
- **Jetson power mode:** 25 W gave about 43% more tok/s than 15 W across eight tiny LLMs. — [yuvrajsingh.io](https://yuvrajsingh.io/posts/jetson-nano-super-benchmark-non-reasoning/)
- **Jetson runtime choice:** on a 2B VLM, TensorRT Edge-LLM ran at 60 tok/s and vLLM at 56, vs 38 for llama.cpp (about 1.5x). — [Hokwang Choi](https://hokwangchoi.com/blog/vlm-benchmarks/)
- **Clustering:** four Pi 5s with distributed-llama reached 15.1 tok/s on Qwen3-30B-A3B, about 2x a single board. llama.cpp RPC scaled poorly. — [LinuxGizmos](https://linuxgizmos.com/raspberry-pi-5-cluster-runs-qwen3-30b-a3b-at-15-tokens-s-on-cpu/)
- **Speculative decoding (no Pi data):**
  - A llama.cpp guide reports a draft model taking an integrated GPU from about 5 to about 11 tok/s, with draft depth 3 optimal. — [MindStudio, llama.cpp speculative decoding guide](https://www.mindstudio.ai/blog/llama-cpp-speculative-decoding-guide)
  - prima.cpp reports a 25-45% further latency reduction from speculative decoding on home clusters. — [prima.cpp, arXiv 2504.08791](https://arxiv.org/pdf/2504.08791)
  - Research finds speedup depends mostly on draft-model latency rather than draft accuracy. — [Decoding Speculative Decoding, arXiv 2402.01528](https://arxiv.org/pdf/2402.01528)

### Inferences
- **Speculative decoding on a Pi 5 is plausible but unproven.** A 0.6B draft for a 4B target could help, because decode is bandwidth-bound and verification is batched. But the draft also consumes bandwidth and CPU cores that are already saturated, and no one has published Pi numbers. It is likelier to pay off on Jetson (GPU headroom) than on a Pi CPU.
- **Picking a smaller, newer model is often the biggest "trick".** LFM2.5-1.2B and Qwen3.5-0.8B/2B appear repeatedly in 2026 edge tests as the speed leaders (for example 54 tok/s on Jetson and 22 tok/s on an RK3588 CPU).

### Gaps
- I found no measured speculative-decoding (draft-model, EAGLE or n-gram lookup) speedup on Pi 5, RK3588 or Orin Nano.
- I found no Pi 5 measurement of the decode-speed impact of KV cache quantization (only its memory impact can be inferred).
