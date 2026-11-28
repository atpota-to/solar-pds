# Hardware for running LLMs on tiny, low-power computers (state as of late November 2026)

Scope note: This covers hardware only: SBCs, small boxes, add-on accelerators, memory bandwidth and power. The research date is 2026-11-28. Every price is USD MSRP unless stated, and most prices moved several times during 2025-2026 because of the DRAM shortage, so each one carries its date. "Vendor claim" marks numbers the manufacturer published. "Measured" marks numbers from independent testers (Jeff Geerling, CNX Software, academic papers, forum users).

---

## 1. Raspberry Pi: current lineup, AI add-ons, what they can run, and 2025-2026 price changes

### Takeaway
As of Nov 2026 the Pi 5 (up to 16GB) is still the newest flagship. The Pi 6 is not expected before early 2028, and it will have no NPU. DRAM-driven price rises pushed the 16GB Pi 5 from $120 to $385. The AI HAT+ 2 (Hailo-10H, 8GB onboard RAM) does run small LLMs (1.5B-3B), but independent tests show it generates tokens more slowly than the Pi 5's own CPU. Its real benefits are lower power, faster prompt prefill/time-to-first-token, and freeing up the host CPU.

### Cited Findings

**Lineup and roadmap**
- Pi 6 timing: Eben Upton said in a Reddit AMA (May 21, 2026) that Raspberry Pi works on a ~4 to 4.5 year cycle for major platforms, so a Pi 6 should come no earlier than early 2028. He also said the Pi 6 will **not** have an onboard NPU. Reports describe it as "more" rather than different: faster CPU, faster I/O, more DRAM bandwidth, same form factor. These are secondary reports of the AMA, and the spec details are unconfirmed — [OMG! Ubuntu](https://www.omgubuntu.co.uk/2026/05/raspberry-pi-6-2028-no-npu); [It's FOSS](https://itsfoss.com/news/raspberry-pi-6-delayed/); [Jeff Geerling](https://www.jeffgeerling.com/blog/2026/news-about-raspberry-pi-6-and-microcontroller-development/)
- Raspberry Pi says it will keep supporting the Pi 5 ecosystem for at least two more years — [It's FOSS](https://itsfoss.com/news/raspberry-pi-6-delayed/)
- A **Pi 4 3GB** launched in April 2026 to soften the price rises — [CNX Software, Nov 3 2026](https://www.cnx-software.com/2026/11/03/when-will-this-stop-the-raspberry-pi-5-16gb-sbc-now-sells-for-385/)
- I found no announcement of a new Pi SoC or a "Pi 5 successor" in mid/late 2026.

**Price history (DRAM-driven)**
- Rises were announced Oct 1, 2025 and Dec 1, 2025. By the Dec 2025 round the 16GB Pi 5 was $205 — [Tom's Hardware](https://www.tomshardware.com/raspberry-pi/raspberry-pi-5-price-increases-drastically-as-ai-shortage-bites-16gb-version-now-usd205-second-price-increase-in-three-months-over-70-percent-more-expensive-than-original-msrp)
- Feb 2, 2026 official post: further rises of +$10 (2GB), +$15 (4GB), +$30 (8GB), +$60 (16GB) on all Pi 4, Pi 5, CM4 and CM5 products with 2GB or more. The 1GB Pi 4 ($35) and 1GB Pi 5 ($45) were protected, and the Pi 400 stayed at $60. Raspberry Pi called the situation "ultimately a temporary one" and promised to unwind the increases once memory prices abate, while warning that 2026 "looks likely to be another challenging year for memory pricing" — [Raspberry Pi News](https://raspberrypi.com/news/more-memory-driven-price-rises)
- Eben Upton said the LPDDR4 used in Pi 4/5 had risen roughly 7× in price over the previous year (search-summary attribution, from coverage of the price rises) — [Tom's Hardware](https://www.tomshardware.com/raspberry-pi/component-shortages-drive-raspberry-pi-prices-up-by-up-to-23-percent-escalating-lpddr4-lpddr5-costs-trigger-the-third-price-hike-of-the-year)
- April 1, 2026: further rises on all boards with 4GB or more. By late April the Pi 5 8GB was $175 (launch $80, +119%) and the Pi 5 16GB was $305 (launch $120, +154%) — [CNX Software, Apr 28 2026](https://www.cnx-software.com/2026/04/28/what-a-difference-two-years-make-comparing-sbc-prices-in-2024-and-2026/)
- Oct 1, 2026: the Pi 4 2GB went to $67.50 and the Pi 5 2GB to $77.50 (the 2GB Pi 5 launched at $50) — [OMG! Ubuntu](https://www.omgubuntu.co.uk/2026/10/raspberry-pi-2gb-costs-how-much-now)
- Nov 2, 2026 (some outlets say Nov 3): the **Pi 5 16GB rose $80 to $385**, more than 3× its $120 launch price. CM5 16GB variants rose $40, and the Pi 500+ was unchanged — [GamingOnLinux](https://www.gamingonlinux.com/2026/11/raspberry-pi-has-another-price-increase-thanks-to-ai-data-centres/page=1/); [CNX Software](https://www.cnx-software.com/2026/11/03/when-will-this-stop-the-raspberry-pi-5-16gb-sbc-now-sells-for-385/); [Phoronix](https://phoronix.com/news/Raspberry-Pi-5-16GB-385)
- CM5 16GB pricing after Nov 2026: CM5016000 (Lite, no wireless) $375; CM5016016 $400; CM5016032/064 $410; CM5116000 (Lite, wireless) $380; CM5116016 $405; CM5116032/064 $415 — [CNX Software](https://www.cnx-software.com/2026/11/03/when-will-this-stop-the-raspberry-pi-5-16gb-sbc-now-sells-for-385/)
- CNX says the Pi 500+ "starts at $410" (unchanged in Nov) — [CNX Software](https://www.cnx-software.com/2026/11/03/when-will-this-stop-the-raspberry-pi-5-16gb-sbc-now-sells-for-385/). (Caveat: I could not cross-check this against the official product page.)
- The Pi 5 8GB was listed at $175 in a Nov 2026 chart — [HWBusters](https://hwbusters.com/news/raspberry-pi-5-16gb-price-jumps-to-385-and-the-extra-8gb-now-costs-more-than-a-whole-8gb-board/). A search summary of Phoronix October coverage gave 4GB $110 / 8GB $180 / 16GB $305. The $175 vs. $180 discrepancy for 8GB is unresolved — [Phoronix](https://www.phoronix.com/news/Raspberry-Pi-5-2GB-Price-77.50)

**AI HAT+ (original) and AI HAT+ 2**
- The original AI HAT+ (Hailo-8/8L, up to 26 TOPS) is for vision only and cost $110 at the time of the AI HAT+ 2 launch — [Jeff Geerling](https://jeffgeerling.com/blog/2026/raspberry-pi-ai-hat-2); [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- The AI HAT+ 2 was announced Jan 15, 2026: Hailo-10H, 40 TOPS, 8GB LPDDR4X onboard, aimed at LLM/VLM — [Raspberry Pi News](https://www.raspberrypi.com/news/introducing-the-raspberry-pi-ai-hat-plus-2-generative-ai-on-raspberry-pi/); [CNX Software](https://www.cnx-software.com/2026/01/15/raspberry-pi-ai-hat-2-targets-generative-ai-llm-vlm-with-hailo-10h-accelerator/)
- **Price: $130 at launch** — [Jeff Geerling](https://jeffgeerling.com/blog/2026/raspberry-pi-ai-hat-2). **The official product page now (Nov 2026) shows $200** ("Rest of the world" listing), which suggests it too got a memory-driven price rise — [Raspberry Pi product page](https://raspberrypi.com/products/ai-hat-plus-2)
- TOPS precision discrepancy: the official page says 40 TOPS (INT4) — [Raspberry Pi](https://raspberrypi.com/products/ai-hat-plus-2). Geerling's write-up says 40 TOPS INT8 — [Jeff Geerling](https://jeffgeerling.com/blog/2026/raspberry-pi-ai-hat-2)
- **Measured LLM generation speed (CNX, Jan 2026)**, Pi 5/CM5 CPU vs. AI HAT+ 2, in tokens/s: DeepSeek-R1-Distill-Qwen-1.5B 9.04 vs 6.72; Qwen2 1.5B 11.29 vs 5.89; Llama 3.2 3B 4.78 vs 2.60; Qwen2.5-Instruct 1.5B 11.73 vs 6.74; Qwen2.5-Coder 1.5B 10.26 vs 8.06. CNX notes the Hailo numbers include prompt evaluation, so pure generation may be slightly higher — [CNX Software review](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- Measured power, DeepSeek-R1 1.5B: Pi 5 (2GB) + AI HAT+ 2 drew 7.2-7.6 W. The same model on CPU via Ollama on a CM5 dev kit drew 10.2-10.6 W — [CNX Software review](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- Supported LLMs (hailo-ollama, Hailo GenAI Model Zoo 5.1.1): deepseek_r1_distill_qwen:1.5b, llama3.2:3b, qwen2.5-coder:1.5b, qwen2.5-instruct:1.5b, qwen2:1.5b. VLM demo: Qwen2-VL-2B-Instruct. The largest model tested was ~3B. You cannot bring arbitrary GGUF models; only Hailo-compiled models run — [CNX Software review](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- Upton's explanation (via CNX): tokens/s is similar because **both the Pi 5 and the Hailo-10H use LPDDR4X-4267, so both are memory-bandwidth-limited**. The design goals were faster time-to-first-token and offloading the host CPU — [CNX Software review](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- Raspberry Pi's own example (vendor): prefilling 96 tokens with Qwen2.5-1.5B (4-bit) took 2039 ms on the Pi 5 CPU (llama.cpp) vs. 320 ms on the Hailo-10H. This covers prefill only, not generation — [Raspberry Pi News](https://www.raspberrypi.com/news/introducing-the-raspberry-pi-ai-hat-plus-2-generative-ai-on-raspberry-pi/)
- Geerling (8GB Pi 5): "The Pi's built-in CPU trounces the Hailo 10H". It is only close on Qwen2.5-Coder 1.5B, and the Hailo is "slightly more efficient in most cases". The Hailo-10H tops out at ~3 W while the Pi 5 SoC can draw ~10 W. Hailo's example code was not updated, running inference and vision together caused segfaults or "device not ready" errors, and 8GB is too small for the mid-size models a 16GB Pi can run on CPU. His verdict: "a solution in search of a problem" for most users, though possibly useful as a dev kit for products built around the 10H — [Jeff Geerling](https://jeffgeerling.com/blog/2026/raspberry-pi-ai-hat-2)
- Contradictory claim: raspberry.tips says the AI HAT+ 2 is 10-25× faster than the CPU. This conflicts with both independent tests and appears to be unsupported — [raspberry.tips](https://raspberry.tips/en/raspberrypi-tutorials/raspberry-pi-ai-hat-2-hailo-10h-40-tops-local-llms)

**Pi CPU-only LLM performance (measured)**
- Geerling ai-benchmarks, Llama 3.2 3B via Ollama, token generation: Pi 5 8GB 4.61 tok/s at 13.9 W peak; Pi 5 16GB 4.88 tok/s at 11.9 W; Pi 500+ 16GB 5.55 tok/s at 13 W; Pi 400 4GB 1.60 tok/s at 6 W — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- Geerling also ran Qwen3 30B-A3B (a MoE model) on a 16GB Pi 5 CPU with llama.cpp: it works but is "not a speed demon" (no tok/s given) — [Jeff Geerling](https://jeffgeerling.com/blog/2026/raspberry-pi-ai-hat-2)
- Academic study (arXiv 2511.07425, Nov 2025; Ollama and Llamafile, q4_k_m, 25 models): on the Pi 5, models up to 1.5B ran at 5-15 tok/s, 3B models at 2-5 tok/s, and sub-360M models at >20 tok/s. Peak power was 10 W on the Pi 5 and 8 W on the Pi 4 — [arXiv](https://arxiv.org/html/2511.07425v1)
- The Pi CM5 + external GPU path (via PCIe) gives large speedups at desktop power, e.g. CM5 16GB + RTX 4090: 235.6 tok/s at 290 W; + RTX 3060: 112.8 tok/s at 192 W (Llama 3.2 3B, llama.cpp Vulkan) — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)

### Inferences
- A 16GB Pi 5 at $385 is no longer a cheap LLM box. The extra 8GB over the 8GB model ($175) now costs more than a whole 8GB board. For LLM use, buyers should compare it against N150 mini PCs and Mac minis (see section 4).
- The AI HAT+ 2 makes sense mainly when the Pi 5 has little RAM (CNX ran it on a 2GB Pi 5) or when the CPU must stay free for other work, such as vision. For pure chat throughput on 1.5B-3B models, the bare Pi 5 CPU is faster. At $200 (current listing) it is hard to justify over buying more RAM, except for power-constrained builds that save ~3 W.
- Since the Pi 6 will not have an NPU, any LLM speedup on the next Pi will come from more DRAM bandwidth, which supports the bandwidth argument in section 6.

### Gaps
- I could not confirm the official current (Nov 2026) prices for the Pi 5 4GB/8GB, Pi 500 and Pi 500+ from raspberrypi.com directly. Figures above come from news coverage and conflict slightly ($175 vs. $180 for 8GB).
- I could not confirm when or why the AI HAT+ 2 went from $130 to $200. Only the current product page figure is known.
- I found no official tokens/s figure from Raspberry Pi/Hailo for generation (as opposed to prefill) on the AI HAT+ 2.
- I found no other Pi-specific LLM add-ons from Raspberry Pi itself in 2026 beyond the AI HAT+ 2.

---

## 2. Other ARM / RISC-V SBCs with NPUs (Rockchip, CIX, Qualcomm, Huawei Ascend, MediaTek, RISC-V)

### Takeaway
Most SoC NPUs are of little or no use for LLM token generation. RK3588's NPU (via RKLLM) is about the same as or slower than its CPU for generation and mainly helps prefill. CIX P1's NPU is effectively unusable for LLMs, and Qualcomm NPUs need vendor-converted models with short context. The better small-board options are those with **more and faster RAM**: CIX P1 boards (up to 64GB, ~96 GB/s theoretical), SpacemiT K3 RISC-V (up to 32GB), and Rockchip's RK182X co-processors with stacked DRAM. All of them were hit by 2-3× DRAM price rises in 2026.

### Cited Findings

**Rockchip RK3588/RK3588S (Orange Pi 5 family, Radxa ROCK 5)**
- Memory: four 16-bit channels of LPDDR4/4X/5. With LPDDR4X-4267 the theoretical peak is ~34 GB/s. Measured copy bandwidth on a ROCK 5A varied from 3.3 to 22.6 GB/s depending on the test — [Radxa forum](https://forum.radxa.com/t/rock-5a-lpddr4x-memory-bandwidth/19293)
- RKLLM (NPU) measured: DeepSeek-R1-Distill-Qwen-1.5B ran at ~15 tok/s on the RK3588 NPU — [CNX Software, Feb 2025](https://cnx-software.com/2025/02/09/deepseek-rockchip-rk3588-npu-ai-acceleration-15-tokens-per-second); a ROCK 5B user reported "pure CPU one is faster on my Rock5B (18 t/s)" and said the NPU "doesn't improve text generation speed, which is RAM bandwidth-limited; it improves the prompt eval time" — [CNX Software comments, via search summary](https://cnx-software.com/2025/02/09/deepseek-rockchip-rk3588-npu-ai-acceleration-15-tokens-per-second)
- llama.cpp CPU on RK3588: 22.57 tok/s for Qwen2.5-1.5B-Instruct Q4_K_M. Turing Pi warns that RKLLM and llama.cpp numbers are not controlled comparisons — [Turing Pi](https://turingpi.com/?p=722203)
- An Armbian forum thread title reports RKNPU utilization "still capped at ~35-42% under INT8/INT4 for llama.cpp/MLC-LLM in 2025H2" (thread title only; I did not read the details) — [Armbian forum](https://forum.armbian.com/topic/56294-rk3588s-on-armbian-noblejammy-actual-rknpu-utilization-still-capped-at-~35-42-under-int8int4-for-llamacpp-mlc-llm-in-2025h2)
- Academic measurement (Orange Pi 5 Pro, RK3588S): 3B-7B models at 1.5-5 tok/s, 1B-1.5B at 5-15 tok/s, peak power 14 W with 8 cores (9 W with 4 cores). Llamafile was 3-4× faster than Ollama on 4 cores, peaking at 27.5 tok/s on TinyLlama-1B — [arXiv 2511.07425](https://arxiv.org/html/2511.07425v1)
- Prices (DRAM-inflated): Orange Pi 5 Ultra 16GB went from $125 at launch to $309 in Apr 2026 (+148%). Radxa ROCK 5B+ 8GB went from $90 to $129.99 and was sold out, with third-party AliExpress listings as high as $450 — [CNX Software, Apr 2026](https://www.cnx-software.com/2026/04/28/what-a-difference-two-years-make-comparing-sbc-prices-in-2024-and-2026/). Orange Pi 5 Max 16GB listings were $346.99 (ChipRadar data) and $369.99 (Newegg), dates unclear — [dev.to](https://dev.to/revenueclaw/orange-pi-5-max-vs-rock-5b-the-32gb-sbc-battle-in-2026-3ho0); [Newegg](https://www.newegg.com/p/3C6-038N-01TG4)
- Orange Pi, Radxa, Hardkernel and Banana Pi all raised prices in 2026 (no figures given) — [CNX Software, Nov 2026](https://www.cnx-software.com/2026/11/03/when-will-this-stop-the-raspberry-pi-5-16gb-sbc-now-sells-for-385/)

**Newer Rockchip silicon**
- RK3668 (announced July 2025): 10-core Cortex-A730/A530 with a 16 TOPS NPU, announced alongside the RK182X LLM/VLM co-processor — [CNX Software](https://www.cnx-software.com/2025/07/18/rockchip-unveils-rk3668-10-core-arm-cortex-a730-cortex-a530-soc-with-16-tops-npu-rk182x-llm-vlm-co-processor/)
- RK1820 (2.5GB stacked DRAM, for ~3B models) and RK1828 (5GB, for ~7B models): 20 TOPS INT8, 3D-stacked in-package DRAM, attached over PCIe 2.1 x1. Compatible hosts are RK3568/RK3572/RK3576/RK3588 — [Forlinx](https://www.forlinx.net/product/rk182x-m2-computing-card-193.html); [CNX Software, Dec 2025](https://www.cnx-software.com/2025/12/30/rockchip-rk1820-rk1828-so-dimm-and-m-2-llm-vlm-ai-accelerator-modules-devkits-and-benchmarks/)
- RK1828 performance (vendor-linked): ~102 tok/s Qwen2.5-3B and ~70 tok/s Qwen2.5-7B on an OK3588-C host. Not independently verified — [CNX Software](https://www.cnx-software.com/2025/12/30/rockchip-rk1820-rk1828-so-dimm-and-m-2-llm-vlm-ai-accelerator-modules-devkits-and-benchmarks/). CNX's AI HAT+ 2 review says that against the RK1820/RK1828, the Hailo-10H is "in a different league" (i.e., far slower) for LLMs — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- Pricing: Firefly RK182X dev kit (RK3588 SoM, 8GB) $889 with RK1820 or $1,029 with RK1828; DFRobot RK1828 M.2 module $249. Seeed announced a reComputer RK3576 + RK1820 kit — [CNX Software](https://www.cnx-software.com/2025/12/30/rockchip-rk1820-rk1828-so-dimm-and-m-2-llm-vlm-ai-accelerator-modules-devkits-and-benchmarks/); [DFRobot](https://www.dfrobot.com/product-3142.html); [LinuxGizmos](https://linuxgizmos.com/rockchip-rk3576-module-powers-edge-ai-dev-kit-with-20-tops-rk1820-accelerator/)
- The next-gen RK1860 was expected Q2/Q3 2026. I found no confirmation that it shipped — [CNX Software](https://www.cnx-software.com/2025/12/30/rockchip-rk1820-rk1828-so-dimm-and-m-2-llm-vlm-ai-accelerator-modules-devkits-and-benchmarks/)

**CIX P1 (Orange Pi 6 Plus, Radxa Orion O6/O6N)**
- Orange Pi 6 Plus: 12-core CIX P1, "45 TOPS" combined AI, up to 64GB LPDDR5-5500 on a 128-bit bus. Launch prices were $199 (16GB) and $249 (32GB) — [CNX Software, Oct 2025](https://www.cnx-software.com/2025/10/15/orange-pi-6-plus-cix-p1-sbc-64gb-lpddr5-45-tops-ai-performance/). Theoretical bandwidth is ~96 GB/s — [Boiling Steam review](https://boilingsteam.com/orange-pi-6-plus-review/). US prices are much higher: Newegg 32GB listings ranged from ~$448 to $1,758 across sellers — [Newegg](https://www.newegg.com/p/37E-02SD-00012); [Liliputing](https://liliputing.com/?p=186387)
- Measured (Korean review, 2026): the only practical config was Qwen3.5 4B Q4_K_M on llama.cpp Vulkan at 9.7 tok/s (~5.3GB RAM). Qwen3.5 35B-A3B IQ2_XXS on vanilla llama.cpp CPU managed 1.07 tok/s. The NPU is "optimized for vision" and "practically unusable" for LLMs. **Idle power was ~15-16 W**, higher than RK3588 boards — [wikidocs review](https://wikidocs.net/blog/@jaehong/11690/)
- Radxa forum: ~15.4 tok/s for Qwen3-30B-A3B Q4_K_M with ik_llama.cpp on CPU (7 threads) on CIX P1. Mainline llama.cpp ran ~10% differently, and Mali-G720 Vulkan tuning work is ongoing — [Radxa forum](https://forum.radxa.com/t/llama-cpp-benchmarks/27813)
- Radxa Orion O6 (CIX P1) appears in Geerling's DeepSeek R1 14B table (figure not extracted here) — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- A smaller, cheaper Orange Pi 6 (non-Plus, CIX CD8180, 2.5GbE) was announced June 2026 — [CNX Software](https://www.cnx-software.com/2026/06/25/orange-pi-6-cix-cd8180-12-core-arm-sbc-gets-2-5gbe-networking-smaller-form-factor-drops-battery-support/)

**Qualcomm-based boards**
- Radxa Dragon Q6A (QCS6490): launched from $59.50 (4GB) in Oct 2025, with a 6GB version at ~$72 on AliExpress — [CNX Software](https://www.cnx-software.com/2025/10/27/radxa-dragon-q6a-a-qualcomm-qcs6490-edge-ai-sbc-with-gbe-wifi-6-three-camera-connectors/). Radxa's own NPU (QAIRT) numbers for Qwen2.5-0.5B: ~309 tok/s prefill and ~24.3 tok/s generation at 1024 context — [Radxa docs](https://docs.radxa.com/en/dragon/q6a/app-dev/npu-dev/LLM/qwen2-5-0-5b-qairt-v68). A user running Llama 3.2 1B on the NPU found the context fixed at 1024 tokens — [Radxa forum](https://forum.radxa.com/t/finally-got-llama-3-2-1b-running-on-the-dragon-q6a-npu-armbian-ubuntu-24-04/31144)
- Radxa Dragon Q8B (CPU): 12.30 tok/s Llama 3.2 3B at 24.3 W peak (Geerling) — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- Arduino VENTUNO Q (announced Mar 9, 2026): Qualcomm Dragonwing IQ8 (QCS8275), Hexagon NPU rated 40 dense TOPS, 16GB RAM, 64GB storage, plus an STM32H5 MCU. Arduino says it is "optimized for local LLM, agentic AI" — [Arduino blog](https://blog.arduino.cc/2026/03/09/introducing-arduino-ventuno-q-your-new-ai-robotics-and-actuation-platform/); [Qualcomm](https://www.qualcomm.com/news/releases/2026/03/arduino-announces-arduino-ventuno-q----powered-by-qualcomm-drago). **Price rose from $299 (introductory) to $399 on Oct 19, 2026** — [CNX Software](https://www.cnx-software.com/2026/11/03/when-will-this-stop-the-raspberry-pi-5-16gb-sbc-now-sells-for-385/). A forum user claims it runs up to 14B models within ~15 W (anecdotal) — [element14 community](https://community.element14.com/products/arduino/f/arduino-forum/56978/are-you-looking-out-for-the-arduino-ventuno-q?pifragment-6942=3)

**Huawei Ascend boards (Orange Pi)**
- Orange Pi AIpro (Ascend 310B, 4× Cortex-A76, 20 TOPS INT8 claimed): JD.com launch price 889 RMB (8GB). I found no LLM tok/s benchmarks — [Hackster](https://www.hackster.io/news/orange-pi-goes-after-high-performance-edge-ai-partners-with-huawei-for-orange-pi-aipro-ba9d79068797); [CNX Software](https://www.cnx-software.com/2025/02/14/orange-pi-aipro-sbc-8-tops-huawei-ascend-ai-soc-ubuntu-openeuler/)
- Orange Pi AI Studio Pro (Ascend 310, 352 TOPS claimed, up to 192GB): a mini PC rather than an SBC, connected over a single USB-C port — [Tom's Hardware](https://www.tomshardware.com/tech-industry/artificial-intelligence/orange-pi-ai-studio-pro-mini-pc-debuts-with-huawei-ascend-310-and-352-tops-of-ai-performance-also-features-up-to-192gb-of-memory-but-relies-on-a-single-usb-c-port)

**RISC-V with AI acceleration**
- SpacemiT K3: 8-core RVA23 RISC-V, 60 TOPS "AI engine", TDP 15-25 W, up to 32GB LPDDR5 — [LinuxGizmos](https://linuxgizmos.com/spacemit-k3-integrates-8-core-risc-v-cpu-cluster-and-60-tops-ai-engine/); [CNX Software](https://www.cnx-software.com/2026/05/11/rva23-pico-itx-sbc-spacemit-k3-octa-core-risc-v-ai-soc-up-to-32gb-ram-256gb-ufs/)
- Boards from Sipeed, Banana Pi (BPI-SM10), the Jupiter 2, and the Firefly AIBOX-K3 mini PC (May 2026). Prices run ~$299-309 for 8GB and ~$629-639 for 32GB — [Wccftech](https://wccftech.com/sipeed-crams-32gb-lpddr5-60-tops-npu-compact-risc-v-board-hits-15-tokens-s-ai-llms/); [CNX Software](https://www.cnx-software.com/2026/01/30/jupiter-2-an-rva23-compliant-sbc-powered-features-spacemit-k3-octa-core-risc-v-ai-soc-up-to-32gb-ram-256gb-ufs/); [CNX Software](https://www.cnx-software.com/2026/05/12/firefly-aibox-k3-an-edge-ai-mini-pc-powered-by-spacemit-k3-risc-v-soc/)
- Vendor claims: 30B-class models at >10 tok/s, and Qwen3.5 35B at up to 15 tok/s. These are presumably MoE models with ~3B active parameters; not independently verified — [TweakTown](https://www.tweaktown.com/news/111564/sipeeds-new-k3-risc-v-sbcs-can-run-30b-parameter-llms-at-10-tokens-per-second/index.html); [Wccftech](https://wccftech.com/sipeed-crams-32gb-lpddr5-60-tops-npu-compact-risc-v-board-hits-15-tokens-s-ai-llms/). A community llama.cpp series benchmarks K3's "AI cores" against standard RVV — [DEV Community](https://dev.to/gounthar/benchmarking-llamacpp-on-spacemit-k3-risc-v-ai-cores-vs-standard-rvv-part-4-10mc)
- Canonical says Ubuntu 26.04 LTS will support RVA23 systems such as the K3 — [Wccftech, via search summary](https://wccftech.com/sipeed-crams-32gb-lpddr5-60-tops-npu-compact-risc-v-board-hits-15-tokens-s-ai-llms/)

### Inferences
- On every SBC with an integrated NPU that I checked (RK3588, CIX P1, QCS6490), LLM generation is best done on the CPU or GPU with llama.cpp. NPUs need vendor toolchains (RKLLM, QAIRT, Hailo DFC), support only a short list of converted models, and often fix the context length (1024 on Dragon Q6A). They mostly help with prefill and power.
- MoE models with ~3B active parameters (Qwen3-30B-A3B, Qwen3.5-35B-A3B) suit these boards especially well. They give 30B-class quality at 3B-class bandwidth cost, which is why CIX P1 reaches ~15 tok/s and K3 vendors claim 10-15 tok/s. The catch is that the board needs ≥24-32GB RAM, and that tier is exactly where 2026 DRAM pricing hurts most.
- The RK1820/RK1828 approach (small, fast stacked DRAM next to the accelerator) is architecturally the right answer to the bandwidth problem. But the boards are pricey ($249 M.2; $889+ kits), capacity is tiny (2.5-5GB, so ≤7B models), and they need Rockchip hosts and the RKNN3 toolkit.

### Gaps
- **RK3688**: I found no information on an "RK3688" chip; it may not exist under that name. The closest are the RK3668 (announced July 2025) and the RK1820/1828/1860 co-processors. Shipping status of RK3668 boards as of Nov 2026 is unknown.
- **RK3576** LLM benchmarks on CPU/NPU were not gathered.
- **MediaTek Genio** boards (e.g., Genio 510/700/1200): no LLM-relevant data found in this research.
- Orange Pi 5 Plus 32GB current price, and whether 32GB RK3588 boards are still in stock: not found.
- Measured power under LLM load for CIX P1, SpacemiT K3 and the VENTUNO Q: not found. Only idle (CIX) or TDP (K3) figures are available.
- Independent K3 LLM benchmarks: not found.

---

## 3. NVIDIA Jetson (Orin Nano Super, Orin NX, AGX Orin, Thor, and the new Orin Nano 2)

### Takeaway
Jetson boards have the most mature GPU-accelerated LLM software of any small board (CUDA, llama.cpp, MLC, vLLM, TensorRT-Edge-LLM). The 8GB Orin Nano Super (102 GB/s) runs 8B models at ~18-19 tok/s. However, NVIDIA raised Jetson prices by up to 101% in July 2026: the Nano Super dev kit went from $249 to $399, and the AGX Thor dev kit from $3,499 to $5,499. The announced Orin Nano 2 (8GB LPDDR5X, 120 GB/s) does not ship until H1 2027.

### Cited Findings
- **July 22, 2026 price increases** (old → new): Orin Nano Super Dev Kit $249 → $399 (+60%); Orin Nano 8GB module $299 → $399; Orin Nano 4GB module $199 → $349; Orin NX 16GB $599 → $999; Orin NX 8GB $399 → $649; AGX Orin 32GB $899 → $1,799; AGX Orin 64GB $1,599 → $2,999; AGX Orin Dev Kit $1,999 → $3,499; Jetson T4000 $1,999 → $2,999; T5000 $2,999 → $4,999; AGX Thor Dev Kit $3,499 → $5,499. Module prices are 1K-unit. NVIDIA had earlier "phased out several Jetson modules due to high LPDDR4 prices" — [CNX Software](https://cnx-software.com/2026/07/22/nvidia-increases-the-price-of-jetson-modules-and-devkits-by-up-to-101)
- At the new prices, NVIDIA's US marketplace listed all three dev kits as out of stock — [Magica](https://magica.com/news/nvidia-jetson-price-increases); [HWBusters](https://hwbusters.com/news/nvidia-jetson-prices-jump-up-to-101-the-249-orin-nano-super-is-now-399/)
- Earlier in 2026 (April) the Orin Nano dev kit was still $249 but sold out in most places — [CNX Software](https://www.cnx-software.com/2026/04/28/what-a-difference-two-years-make-comparing-sbc-prices-in-2024-and-2026/)
- Orin Nano Super memory bandwidth is 102 GB/s (as the baseline the Orin Nano 2 is compared against) — [ServeTheHome](https://www.servethehome.com/nvidia-announces-jetson-orin-nano-2-entry-level-edge-board-gets-new-ampere-silicon/?type=News)
- Measured, Orin Nano Super: Llama-3.1-8B-Instruct (MLC q4f16) decoded at ~18.4 tok/s after JetPack 6.1.1 — [NVIDIA forum](https://forums.developer.nvidia.com/t/jetson-orin-nano-super-dev-kit-performance/318719). NVIDIA's Jetson AI Lab lists Llama 3.1 8B at 19.14 tok/s on Super vs. 14 on the original Orin Nano (vendor) — [Jetson AI Lab](https://jetson-ai-lab.com/benchmarks.html). llama.cpp INT4 Llama-3.1-8B used ~5.2GB of the 8GB shared memory at peak — [Hugging Face forum](https://discuss.huggingface.co/t/running-8b-llama-on-jetson-orin-nano-using-only-2-5gb-of-gpu-memory/174180)
- **Jetson Orin Nano 2** (announced Aug 25, 2026): 78 TOPS, 8GB, 8-core Arm, same form factor as the Orin Nano Super. Vendor claims: 2× the inference performance of the Orin Nano Super and 40% less power for the same performance in the 15 W mode. Module and dev kit availability is **H1 2027**, with no price announced — [NVIDIA Newsroom](https://nvidianews.nvidia.com/news/nvidia-announces-jetson-orin-nano-2-robotics-computer-to-redefine-entry-level-edge-ai). Coverage puts memory at 8GB LPDDR5X with up to 120 GB/s (up from 102 GB/s) — [ServeTheHome](https://www.servethehome.com/nvidia-announces-jetson-orin-nano-2-entry-level-edge-board-gets-new-ampere-silicon/?type=News); [LinuxGizmos](https://linuxgizmos.com/upcoming-jetson-orin-nano-2-boosts-edge-ai-performance-to-78-tops/); [JetsonHacks](https://jetsonhacks.com/2026/09/04/jetson-orin-nano-2/)
- **Jetson AGX Thor**: up to 2070 FP4 TFLOPS (sparse), 128GB 256-bit LPDDR5X at 273 GB/s, 40-130 W, 14-core Neoverse-V3AE CPU, 2,560-core Blackwell GPU — [NVIDIA](https://nvidia.com/en-us/autonomous-machines/embedded-systems/jetson-thor/); [ServeTheHome](https://www.servethehome.com/nvidia-jetson-agx-thor-developer-kit-blackwell-for-robotics/2/); [RobotShop](https://www.robotshop.com/products/yahboom-jetson-agx-thor-developer-kit-with-128gb-ram2070-fp4-tflops-1tb-developer-kit)
- On the same llama.cpp build, DGX Spark processed prompts ~1.9× faster than Thor. Thor and Spark have similar memory bandwidth, but Thor's CPU is slower — [JetsonHacks](https://jetsonhacks.com/2025/10/31/nvidia-jetson-agx-thor-vs-dgx-spark-benchmarks/); [NVIDIA forum, via search summary](https://forums.developer.nvidia.com/t/dgx-spark-vs-amd-strix-halo/348751)
- NVIDIA claimed a 3.5× gen-AI performance increase on Thor within 5 weeks of launch via a new vLLM container (vendor, concurrent-request throughput) — [NVIDIA forum](https://forums.developer.nvidia.com/t/announcing-new-vllm-container-3-5x-increase-in-gen-ai-performance-in-just-5-weeks-of-jetson-agx-thor-launch/346634)

### Inferences
- Even at $399, the Orin Nano Super is roughly the same price as an 8GB Pi 5 + AI HAT+ 2 ($175 + $200). It offers ~6× the memory bandwidth (102 vs ~17 GB/s) and a mature CUDA stack, so for 8GB-class models it is the strongest small board. Its hard limit is 8GB of shared memory, which caps it at ~8B dense models at Q4 with modest context.
- Orin NX 16GB ($999 module, plus a carrier) and AGX Orin 32/64GB ($1,799/$2,999 modules) now cost more than most mini PCs with more memory. For a hobbyist "LLM box" they only make sense if CUDA or robotics I/O is required.
- Thor (273 GB/s) has the same bandwidth as DGX Spark but a weaker CPU and a higher dev kit price ($5,499), so it is a robotics part rather than an LLM-appliance choice.

### Gaps
- I found no independent llama.cpp tok/s measurement tied to a specific Orin Nano Super power mode (7/15/25 W), and no measured wall power under LLM load.
- Orin Nano Super idle power: not found.
- Orin Nano 2 price: not announced.
- Which Jetson modules were "phased out" in 2026: not named in sources.

---

## 4. "Slightly bigger but still small" boxes: N100/N150, Ryzen AI / Strix Halo, Mac mini, DGX Spark, pocket AI boxes

### Takeaway
These boxes set the upper bounds for an "LLM in a small box". An Intel N150 mini PC (~26 W peak) generates about twice as fast as a Pi 5. A Mac mini (M4: 41 tok/s on a 3B model at ~30 W) is by far the most efficient per watt among measured systems. The 128GB unified-memory boxes (Strix Halo ~$2.7k-4k; DGX Spark now $6,950) run 120B MoE models at ~33-40 tok/s, but draw ~100-130 W and their prices rose sharply in 2026. Tiiny AI's Pocket Lab (80GB, 65 W, claims 120B at ~21 tok/s) is crowdfunded, and I found no confirmed deliveries or independent reviews.

### Cited Findings

**Intel N150 / x86 mini PCs and Ryzen AI laptops**
- GMKtec G3 Plus (Intel N150, 16GB): 9.06 tok/s Llama 3.2 3B at 26.4 W peak (0.34 tok/s/W). Framework 13 (Ryzen AI 5 340, CPU): 23.81 tok/s at 51.1 W — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- x86 SBC price inflation: the Radxa X4 (Intel N100, 8GB) went from $79.96 to $265.99 (+233%). The UP Xtreme i14 (Core 5 125H, 16GB) went from $749 to $1,149 — [CNX Software, Apr 2026](https://www.cnx-software.com/2026/04/28/what-a-difference-two-years-make-comparing-sbc-prices-in-2024-and-2026/)

**AMD Strix Halo (Ryzen AI Max+ 395, 128GB)**
- Corsair AI Workstation 300 is $2,699.99-$3,399.99 (top model up from ~$2,299 at launch) — [Notebookcheck](https://www.notebookcheck.net/Corsair-confirms-new-pricing-for-AMD-Strix-Halo-mini-PC-with-up-to-96-GB-VRAM.1269183.0.html); [Tom's Hardware](https://www.tomshardware.com/desktops/mini-pcs/corsairs-strix-halo-ai-workstation-300-gets-even-more-expensive-amid-the-rampocalypse-ryzen-ai-max-395-flagship-now-sits-at-usd3-399). AMD's own Ryzen AI Halo 128GB mini PC is $3,999 (US launch ~July 2026) — [Tom's Hardware](https://www.tomshardware.com/desktops/mini-pcs/amd-challenges-nvidias-dgx-spark-with-usd3-999-ryzen-ai-halo-with-windows-11-support-strix-halo-desktop-undercuts-nvidia-by-usd700-packs-128gb-of-unified-memory); [TweakTown](https://www.tweaktown.com/news/112183/amds-ryzen-ai-halo-ai-mini-pc-launches-in-the-us-with-128gb-memory-and-a-3-999-price-tag/index.html). GMKtec EVO-X3 is $3,600, compared with ~$2,060 for the EVO-X2 at its Apr 2025 launch — [TechRadar](https://techradar.com/pro/gmktecs-new-usd3-600-mini-pc-recycles-ryzen-ai-max-395-cpu-adds-proprietary-openclaw-agent-and-towering-skyscraper-design); [TweakTown](https://www.tweaktown.com/news/104311/gmktec-mini-pc-with-ryzen-ai-max-395-strix-halo-to-retail-for-over-2000-launches-april-7/index.html). Phoronix reviewed the AMD Ryzen AI Halo favorably for its fully open-source software stack — [Phoronix](https://www.phoronix.com/review/amd-ryzen-ai-halo/4)
- Memory is LPDDR5x-8000 (Framework Desktop) — [ServeTheHome](https://www.servethehome.com/framework-desktop-review-a-solid-amd-strix-halo/4/)
- Measured (community): gpt-oss-120b at ~33 tok/s single node, ~98 W (Vulkan). ROCm llama-bench gave tg128 41.5 tok/s and pp512 684 tok/s on gpt-oss-120b MXFP4 — [Framework community](https://community.frame.work/t/will-the-ai-max-395-128gb-be-able-to-run-gpt-oss-120b/73280). Geerling measured the Framework Desktop (128GB) at 88.14 tok/s Llama 3.2 3B at 133 W — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)

**NVIDIA DGX Spark (GB10, 128GB)**
- Price history: $3,999 at launch (Oct 2025), $4,699 (Feb 2026, "memory supply constraints"), then **$6,950 by Oct 2026** (~75% above launch). A **64GB model at $4,999** launched Oct 23, 2026 via Acer, ASUS, Dell, Gigabyte, HP and MSI. NVIDIA expects tight DRAM through 2028 — [Tom's Hardware](https://www.tomshardware.com/desktops/mini-pcs/nvidia-dgx-spark-gets-18-percent-price-increase-as-memory-shortages-bite-founders-edition-now-usd4-699-up-from-usd3-999); [The Register](https://www.theregister.com/a/5300622); [TweakTown](https://www.tweaktown.com/news/113885/nvidias-new-dgx-spark-has-half-the-ram-and-costs-more-than-the-original-128gb-model-did-at-launch/index.html)
- Bandwidth is 273 GB/s LPDDR5X, which Tom's Hardware calls the main limit on token generation — [Tom's Hardware review](https://www.tomshardware.com/pc-components/gpus/nvidia-dgx-spark-review/3)
- gpt-oss-120b single-batch generation: Strix Halo ~34 tok/s vs. Spark ~39 tok/s (llama.cpp). Other roundups call it roughly a tie at 34-38 tok/s — [DEV Community](https://dev.to/jovan_chan_9500711396d4e6/amd-ryzen-ai-halo-vs-nvidia-dgx-spark-2026-which-128gb-ai-dev-kit-actually-pays-off-594k); [Hardware Corner](https://www.hardware-corner.net/first-dgx-spark-llm-benchmarks/); [llama.cpp discussion #16578](https://github.com/ggml-org/llama.cpp/discussions/16578)
- Dell Pro Max with GB10: 97.93 tok/s Llama 3.2 3B at 128.5 W peak (Geerling) — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)

**Apple Mac mini**
- On Aug 25, 2026 Apple launched a Mac mini with **M6** ($899, 16GB standard, max 32GB, up to 170 GB/s) and **M5 Pro** ($1,699, up to 64GB, 307 GB/s). Both shipped from Sept 22, 2026, and both are $100 more than the models they replaced. There is no base "M5" Mac mini; the base chip moved straight from M4 to M6 — [Apple Newsroom](https://www.apple.com/newsroom/2026/08/apple-unveils-a-more-powerful-mac-mini-featuring-the-all-new-m6-and-m5-pro/); [9to5Mac](https://9to5mac.com/2026/08/25/apple-announces-new-mac-mini-heres-everything-new/)
- Coverage gives M4 at 120 GB/s, M5 at 153 GB/s and M4 Pro at 273 GB/s for context — [RedShark News, via search summary](https://www.redsharknews.com/mac-mini-m6-m5-pro-price-specs)
- Measured (M4 Mac mini, 10-core, 32GB): 41.31 tok/s Llama 3.2 3B at 30.1 W peak, which is **1.37 tok/s/W, the best efficiency in Geerling's table** — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)

**Pocket / edge AI boxes (2025-2026)**
- Tiiny AI Pocket Lab specs: 12-core ARM CPU, discrete NPU (160 TOPS; some coverage says 190 TOPS total), 80GB LPDDR5X (48GB dedicated to the NPU), 1TB SSD, 65 W envelope. Guinness verified it as the "world's smallest" 100B-class local-model device — [Notebookcheck](https://www.notebookcheck.net/Tiiny-AI-Pocket-Lab-Mini-PC-with-12-core-ARM-CPU-and-80-GB-LPDDR5X-memory-unveiled-ahead-of-CES.1182794.0.html); [TechRadar](https://www.techradar.com/pro/worlds-smallest-ai-supercomputer-achieves-world-record-with-120b-parameter-llm-support-on-device-what-i-dont-understand-though-is-how-it-does-ota-hardware-upgrades); [BackerGuardian](https://backerguardian.com/campaign/tiiny-ai-pocket-lab)
- Vendor claim: 21.14 tok/s on GPT-OSS 120B. Notebookcheck advises waiting for third-party reviews — [Notebookcheck](https://www.notebookcheck.net/Ultra-compact-mini-PC-with-12-core-ARM-CPU-and-160-TOPS-discrete-NPU-gets-pricing-update.1235635.0.html)
- Kickstarter: $1.01M from 728 backers in its first 5 hours, later ~$2.95M from 2,093 backers. Super-early-bird price $1,399 ($1,299 with a deposit). Delivery target August 2026 — [Geeky Gadgets](https://www.geeky-gadgets.com/tiiny-ai-pocket-lab-kickstarter/); [Huxiu](https://www.huxiu.com/article/4848076.html)
- As of Jul 27, 2026 there was "no public confirmation that backer units have shipped", and no independent lab benchmarks — [BackerGuardian](https://backerguardian.com/campaign/tiiny-ai-pocket-lab). Level1Techs forum thread: "Is Tiiny AI Pocket Lab a scam?" — [Level1Techs](https://forum.level1techs.com/t/is-tiiny-ai-pocket-lab-a-scam/248203)

### Inferences
- In cost per token/s per watt, the base Mac mini (M6, $899, 16GB, 170 GB/s, ~30 W peak) now beats a 16GB Pi 5 ($385 board alone, plus case/PSU/SSD, ~17 GB/s) for anyone who can accept macOS and a ~4-5× larger box. The Pi wins only on idle power (~3 W vs. an unmeasured Mac idle), GPIO and cost at the lowest RAM tiers.
- An N150 mini PC sits between the Pi and the Mac: roughly 2× Pi 5 speed at roughly 2× Pi 5 peak power, standard x86 software, and DDR4/DDR5 that the buyer may be able to upgrade. Current 2026 N150 prices were not gathered.
- The 128GB boxes (Strix Halo, DGX Spark) are the only small form factors that run 100B+ MoE models at interactive speed. At ~100-130 W under load and $2.7k-7k they are outside "SBC" territory, but they show how much a 2-3× rise in memory capacity costs in 2026.
- Tiiny AI's claim (120B MoE at ~21 tok/s in 65 W) is plausible only for sparse MoE models with ~5B active parameters on fast LPDDR5X. It remains unverified, and as of my searches delivery was unconfirmed. Treat it as announced/crowdfunded, not shipping.

### Gaps
- Current (Nov 2026) N100/N150 mini PC prices and their idle power: not gathered.
- Measured idle and LLM-load wall power for the M6/M5 Pro Mac mini: not found. Strix Halo and DGX Spark idle power: not found.
- Tiiny AI Pocket Lab delivery status after July 2026: not found (the search covered Oct/Nov 2026 and turned up nothing).
- Other 2026 pocket AI boxes: I found no well-documented alternatives beyond Tiiny AI and the Firefly AIBOX-K3 (section 2). A Google/Synaptics "Coralboard" (~1 TOPS, Gemma 3) is mentioned in section 5 but not verified.

---

## 5. USB/M.2 accelerators for SBCs (Hailo-10H M.2, Coral, Axelera, DeepX, Rockchip RK182X) and whether they help LLMs

### Takeaway
Few add-in accelerators help LLMs on an SBC. Those that do carry their own DRAM: Hailo-10H (4-8GB, LPDDR4X), RK1820/RK1828 (2.5/5GB stacked), Axelera Metis M.2 Max (up to 16GB), and DeepX DX-M1 (1-8GB, sources disagree). Even then, the Hailo-10H is slower than a Pi 5 CPU for generation, and the others lack independent LLM benchmarks or are hard to buy. Google Coral (8MB SRAM) cannot run LLMs.

### Cited Findings
- **Hailo-10H M.2**: general availability July 2025, ~2.5 W typical, AEC-Q100 automotive-qualified. Vendor claims first token in under 1 s and >10 tok/s on 2B models — [Hailo press release](https://hailo.ai/?p=26236); [Embedded Computing Design](https://embeddedcomputing.com/technology/processing/chips-and-socs/hailo-announces-commercial-availability-of-hailo-10h-edge-ai-accelerator-with-generative-ai-capabilities). An Oct 2026 comparison found every LLM in Hailo's model zoo listed below 10 tok/s (best: Llama 3.2 1B at 9.89). The M.2 module costs about $320 with a lead time, is hard for individuals to buy (with quotes "in the thousands" reported on Hailo's forum), and has no independent x86-host LLM benchmarks — [ComputingForGeeks](https://computingforgeeks.com/?p=173764). Mouser lists Hailo-10H M.2 starter kits — [Mouser](https://www.mouser.in/hailo-hailo-10h-m2-starter-kits/)
- On a Pi 5, see section 1: the Hailo-10H generates ~25-50% slower than the Pi CPU but uses ~3 W less and prefills faster — [CNX Software review](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/); [Jeff Geerling](https://jeffgeerling.com/blog/2026/raspberry-pi-ai-hat-2)
- **Rockchip RK1820/RK1828 M.2 / SO-DIMM**: 20 TOPS INT8, 2.5GB/5GB stacked DRAM, PCIe 2.1 x1, Rockchip hosts only (per Forlinx). Vendor-linked figures: 102 tok/s at 3B and 70 tok/s at 7B. DFRobot sells the RK1828 M.2 for $249 — [Forlinx](https://www.forlinx.net/product/rk182x-m2-computing-card-193.html); [CNX Software](https://www.cnx-software.com/2025/12/30/rockchip-rk1820-rk1828-so-dimm-and-m-2-llm-vlm-ai-accelerator-modules-devkits-and-benchmarks/); [DFRobot](https://www.dfrobot.com/product-3142.html); [Geniatech](https://www.geniatech.com/rk1828-rk1820-m2-ai-computing-card/)
- **DeepX DX-M1 / Radxa AICore DX-M1M**: 25 TOPS INT8 at ~3 W, PCIe Gen3 x4. Memory figures conflict: AAEON's M.2 2280 version has 4GB LPDDR5, while Radxa's DX-M1M (M.2 2242) has 1GB LPDDR4X, with DeepX saying up to 8GB is supported. DeepX says it has measured 17 LLM/VLM models on its Sept 2025 SDK (vendor). I found no independent LLM benchmarks — [CNX Software](https://www.cnx-software.com/2026/03/21/radxa-aicore-dx-m1m-m-2-2242-low-power-ai-module-delivers-25-tops-of-edge-ai-performance-for-just-3w-of-power/); [Radxa docs](https://docs.radxa.com/en/aicore/dx-m1); [DigiKey](https://www.digikey.com/en/product-highlight/d/deepx/dx-m1-m2-ai-acceleration-module); [DEEPX](https://deepx.ai/?p=5603)
- **Axelera Metis M.2 Max** (announced Sept 2025): "tuned for LLMs and VLMs", up to 16GB memory, 2× the memory bandwidth of Metis M.2, shipping planned for Q4 2025. Axelera gave no TOPS figure or clear benchmarks — [CNX Software](https://www.cnx-software.com/2025/09/09/axelera-metis-m-2-max-edge-ai-module-doubles-llm-and-vlm-processing-speed/); [Hackster](https://www.hackster.io/news/axelera-ai-unveils-the-metis-m-2-max-a-higher-performance-accelerator-tuned-for-llms-and-vlms-146038cada83); [insideHPC](https://insidehpc.com/2025/09/axelera-ai-announces-metis-m-2-for-llms-at-the-edge)
- **Google Coral Edge TPU**: 8MB on-chip SRAM, designed for vision CNNs, with no attention units. It "will never hold an LLM". Google's own forum guidance points LLM users elsewhere — [d-central](https://d-central.tech/ai-inference-accelerators/); [arXiv 2309.08918](https://arxiv.org/pdf/2309.08918); [Google AI forum](https://discuss.ai.google.dev/t/is-it-possible-to-run-text-models-on-google-coral/26542). A separate 2026 Google/Synaptics "Coralboard" (~1 TOPS, Torq NPU) is reported to run compact Gemma models. This is secondary reporting I did not verify — [pasqualepillitteri.it](https://pasqualepillitteri.it/en/news/3583/coralboard-google-gemma-edge-ai-1-tops-en); [SemiEngineering](https://semiengineering.com/the-edge-llm-offload-story/)
- A general principle stated by an accelerator explainer: local LLM inference "is bound by memory capacity and bandwidth, not raw TOPS" — [d-central](https://d-central.tech/ai-inference-accelerators/)

### Inferences
- For an SBC LLM box, an accelerator is worth adding only if (a) it has its own DRAM that is faster than the host's, and (b) its toolchain supports the models you want. As of Nov 2026, no add-in card meets both conditions for a Pi 5 at a hobbyist price. The Hailo-10H has supported software but is no faster than the CPU. The RK182X cards are fast but tied to Rockchip hosts. The Axelera and DeepX parts lack independent LLM data.
- The Pi 5's single PCIe lane (the RK182X cards' PCIe 2.1 x1 link is similar) is fine for accelerators that keep weights in onboard DRAM, because weights are loaded once. It would be a severe bottleneck for any scheme that streams weights from host RAM.

### Gaps
- Axelera Metis M.2 Max: actual shipping status, price and independent LLM tok/s were not found.
- DeepX DX-M1: LLM tok/s figures and the max model size were not found.
- Hailo-10H M.2 on non-Pi SBCs (e.g., RK3588, x86): no independent benchmark found.
- I found no USB-attached (as opposed to M.2/HAT) accelerator usable for LLMs.

---

## 6. Why memory bandwidth is the main bottleneck for token generation, and bandwidth per platform

### Takeaway
To generate each token, a dense LLM must stream essentially all of its weights from memory, so tokens/s ≈ effective memory bandwidth ÷ model size in bytes. NPU TOPS barely matter for generation; they mostly speed up prompt prefill. Small boards span ~17 GB/s (Pi 5) to ~100-120 GB/s (CIX P1, Jetson Orin Nano Super/Orin Nano 2). Small desktop boxes reach 170-307 GB/s. Measured tok/s across the platforms tracks these numbers closely.

### Cited Findings
- Upton, on why the AI HAT+ 2 is not faster: both the Pi 5 and the Hailo-10H use LPDDR4X-4267, so both are bandwidth-limited — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- An RK3588 user: the NPU "doesn't improve text generation speed, which is RAM bandwidth-limited; it improves the prompt eval time" — [CNX Software, via search summary](https://cnx-software.com/2025/02/09/deepseek-rockchip-rk3588-npu-ai-acceleration-15-tokens-per-second)
- Tom's Hardware on DGX Spark: 273 GB/s "to the entire SoC", so it "isn't going to set any records for tokens generated per second" — [Tom's Hardware](https://www.tomshardware.com/pc-components/gpus/nvidia-dgx-spark-review/3)
- NVIDIA attributes the Orin Nano 2's 2× claim partly to "higher memory bandwidth" — [NVIDIA Newsroom](https://nvidianews.nvidia.com/news/nvidia-announces-jetson-orin-nano-2-robotics-computer-to-redefine-entry-level-edge-ai)
- Pi 5 measured bandwidth: 32-bit LPDDR4X-4267, ~17 GB/s theoretical. Geerling measured ~14 GB/s on the original OS and 9.3 GB/s after a firmware update. Later SDRAM tuning gave a 10-20% speed boost — [Jeff Geerling](https://www.jeffgeerling.com/blog/2024/raspberry-pi-boosts-pi-5-performance-sdram-tuning/); [jeffgeerling.com](https://jeffgeerling.com/node/3424). CNX tinymembench: memcpy ~5.4-5.5 GB/s, memset ~12.4-12.8 GB/s — [CNX Software](https://www.cnx-software.com/2024/08/27/comparison-of-raspberry-pi-5-with-2gb-and-8gb-ram-hardware-benchmarks-and-power-consumption/)

**Bandwidth / capacity / price summary table** (peak theoretical bandwidth unless marked "measured"; prices as dated)

| Platform | Max RAM | Mem bandwidth | LLM-usable accelerator? | Price (date) | Source |
|---|---|---|---|---|---|
| Raspberry Pi 5 | 16GB LPDDR4X | ~17 GB/s (9-14 measured) | No NPU; CPU only | 8GB $175; 16GB $385 (Nov 2026) | [Geerling](https://www.jeffgeerling.com/blog/2024/raspberry-pi-boosts-pi-5-performance-sdram-tuning/), [CNX](https://www.cnx-software.com/2026/11/03/when-will-this-stop-the-raspberry-pi-5-16gb-sbc-now-sells-for-385/) |
| AI HAT+ 2 (Hailo-10H) | 8GB LPDDR4X onboard | LPDDR4X-4267 (same class as Pi 5) | Yes, Hailo-compiled 1.5-3B models only; slower than Pi CPU | $130 launch; $200 listed Nov 2026 | [CNX](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/), [RPi](https://raspberrypi.com/products/ai-hat-plus-2) |
| RK3588 boards (OPi 5 family, ROCK 5) | 16-32GB | ~34 GB/s (LPDDR4X-4267); varies with LPDDR5 | NPU via RKLLM: ≈CPU speed for generation | OPi 5 Ultra 16GB $309 (Apr 2026) | [Radxa forum](https://forum.radxa.com/t/rock-5a-lpddr4x-memory-bandwidth/19293), [CNX](https://www.cnx-software.com/2026/04/28/what-a-difference-two-years-make-comparing-sbc-prices-in-2024-and-2026/) |
| RK1828 co-processor | 5GB stacked | not published ("avoids external DDR bottleneck") | Yes (RKNN3), ≤7B | $249 M.2 | [Forlinx](https://www.forlinx.net/product/rk182x-m2-computing-card-193.html), [DFRobot](https://www.dfrobot.com/product-3142.html) |
| CIX P1 (Orange Pi 6 Plus, Orion O6) | 64GB LPDDR5-5500 | ~96 GB/s (128-bit) | NPU unusable for LLM; CPU/Vulkan GPU | $199/16GB, $249/32GB launch; US listings $448+ | [CNX](https://www.cnx-software.com/2025/10/15/orange-pi-6-plus-cix-p1-sbc-64gb-lpddr5-45-tops-ai-performance/), [Boiling Steam](https://boilingsteam.com/orange-pi-6-plus-review/) |
| SpacemiT K3 (RISC-V) | 32GB LPDDR5 | not found | 60 TOPS engine; vendor LLM claims only | $299 (8GB)-$639 (32GB) | [Wccftech](https://wccftech.com/sipeed-crams-32gb-lpddr5-60-tops-npu-compact-risc-v-board-hits-15-tokens-s-ai-llms/) |
| Arduino VENTUNO Q (QCS8275) | 16GB | not found | 40 TOPS Hexagon (vendor says LLM-optimized) | $399 (from Oct 19 2026) | [CNX](https://www.cnx-software.com/2026/11/03/when-will-this-stop-the-raspberry-pi-5-16gb-sbc-now-sells-for-385/) |
| Jetson Orin Nano Super | 8GB LPDDR5 | 102 GB/s | Yes, CUDA GPU (mature) | $399 dev kit (Jul 2026) | [STH](https://www.servethehome.com/nvidia-announces-jetson-orin-nano-2-entry-level-edge-board-gets-new-ampere-silicon/?type=News), [CNX](https://cnx-software.com/2026/07/22/nvidia-increases-the-price-of-jetson-modules-and-devkits-by-up-to-101) |
| Jetson Orin Nano 2 (H1 2027) | 8GB LPDDR5X | 120 GB/s | Yes, CUDA | not announced | [STH](https://www.servethehome.com/nvidia-announces-jetson-orin-nano-2-entry-level-edge-board-gets-new-ampere-silicon/?type=News) |
| Jetson AGX Thor | 128GB LPDDR5X | 273 GB/s | Yes, CUDA | $5,499 dev kit | [RobotShop](https://www.robotshop.com/products/yahboom-jetson-agx-thor-developer-kit-with-128gb-ram2070-fp4-tflops-1tb-developer-kit), [CNX](https://cnx-software.com/2026/07/22/nvidia-increases-the-price-of-jetson-modules-and-devkits-by-up-to-101) |
| Mac mini M6 | 32GB | up to 170 GB/s | Yes, Metal GPU | $899 (16GB) | [Apple](https://www.apple.com/newsroom/2026/08/apple-unveils-a-more-powerful-mac-mini-featuring-the-all-new-m6-and-m5-pro/) |
| Mac mini M5 Pro | 64GB | 307 GB/s | Yes, Metal GPU | $1,699 | [Apple](https://www.apple.com/newsroom/2026/08/apple-unveils-a-more-powerful-mac-mini-featuring-the-all-new-m6-and-m5-pro/) |
| Strix Halo (Ryzen AI Max+ 395) | 128GB LPDDR5X-8000 | ~256 GB/s (see inference) | Yes, Radeon iGPU (Vulkan/ROCm) | ~$2,700-$4,000 | [STH](https://www.servethehome.com/framework-desktop-review-a-solid-amd-strix-halo/4/), [Tom's](https://www.tomshardware.com/desktops/mini-pcs/amd-challenges-nvidias-dgx-spark-with-usd3-999-ryzen-ai-halo-with-windows-11-support-strix-halo-desktop-undercuts-nvidia-by-usd700-packs-128gb-of-unified-memory) |
| DGX Spark (GB10) | 128GB (or 64GB) | 273 GB/s | Yes, CUDA | $6,950 (128GB), $4,999 (64GB), Oct 2026 | [The Register](https://www.theregister.com/a/5300622), [Tom's](https://www.tomshardware.com/pc-components/gpus/nvidia-dgx-spark-review/3) |
| Tiiny AI Pocket Lab (crowdfunded) | 80GB LPDDR5X | not published | Claimed 160 TOPS dNPU | $1,299-1,399 (Kickstarter) | [Notebookcheck](https://www.notebookcheck.net/Ultra-compact-mini-PC-with-12-core-ARM-CPU-and-160-TOPS-discrete-NPU-gets-pricing-update.1235635.0.html) |

**Measured generation speed and efficiency (same test: Llama 3.2 3B via Ollama, Geerling)**: Pi 400 1.60 tok/s @ 6 W; Pi 5 8GB 4.61 @ 13.9 W; Pi 5 16GB 4.88 @ 11.9 W; Pi 500+ 5.55 @ 13 W; N150 9.06 @ 26.4 W; Radxa Dragon Q8B 12.30 @ 24.3 W; Framework 13 (Ryzen AI 5 340) 23.81 @ 51.1 W; Mac mini M4 41.31 @ 30.1 W; Framework Desktop (Strix Halo) 88.14 @ 133 W; Dell GB10 (Spark) 97.93 @ 128.5 W — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)

### Inferences
- Worked example of the bandwidth ceiling: Llama 3.2 3B at Q4 is roughly 2GB of weights. At the Pi 5's measured 9-14 GB/s, the ceiling is ~4.5-7 tok/s, and Geerling measured 4.6-4.9 tok/s. The Mac mini M4 (120 GB/s) gives a ~60 tok/s ceiling against 41 measured. Both are consistent with bandwidth-bound generation. (The model-size figure is my approximation and was not taken from a cited source.)
- Strix Halo's ~256 GB/s is arithmetic: 8000 MT/s × 256-bit bus ÷ 8 = 256 GB/s. The bus width is from general knowledge, not a fetched source; one roundup lists "~273 GB/s", so treat this as approximate.
- MoE models change the math: only active parameters are read per token. A 30B-A3B model costs about as much bandwidth per token as a 3B dense model but needs about 30B worth of RAM capacity. On small boards, capacity (and its 2026 price) becomes the binding constraint instead of bandwidth.
- Prefill (prompt processing) is compute-bound, and that is where NPUs and GPUs help: Hailo prefill was ~6× faster than the Pi CPU in Raspberry Pi's own example. For RAG or long-prompt workloads, an NPU can matter more than these generation numbers suggest.

### Gaps
- Published bandwidth for SpacemiT K3, QCS6490/QCS8275, Tiiny AI's NPU memory and the Hailo-10H's memory bus width: not found.
- Measured (as opposed to theoretical) bandwidth for CIX P1, Jetson and the Mac minis: not gathered.

---

## 7. Power: realistic watts under LLM load and implications for battery/solar off-grid use

### Takeaway
Measured LLM-load draw is ~7-14 W for a Pi 5 (with or without the AI HAT+ 2) and ~14 W for RK3588 boards. Other measured loads: ~24-26 W for Qualcomm Q8B and N150 boxes, ~30 W peak for a Mac mini M4, and ~100-130 W for 128GB Strix Halo/DGX Spark boxes. For always-on off-grid use, idle draw dominates: a Pi 5 idles at ~2.7-3.5 W (~65-85 Wh/day), while a CIX P1 board idles at ~15-16 W (~370 Wh/day). The Pi-class boards are the only ones that fit easily on a small solar/battery budget.

### Cited Findings
- Pi 5 idle (wall): 2GB board 2.7 W (ondemand governor) / 4.4 W (performance); 8GB board 3.5 W (ondemand) / 5.5 W (performance) — [CNX Software](https://www.cnx-software.com/2024/08/27/comparison-of-raspberry-pi-5-with-2gb-and-8gb-ram-hardware-benchmarks-and-power-consumption/)
- Pi 5 under LLM load: 10 W peak (Ollama, academic study) — [arXiv 2511.07425](https://arxiv.org/html/2511.07425v1). Geerling measured 11.9-13.9 W peak — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks). CM5 dev kit with DeepSeek-R1 1.5B on CPU drew 10.2-10.6 W — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/)
- Pi 5 2GB + AI HAT+ 2 running DeepSeek-R1 1.5B: 7.2-7.6 W. The Hailo-10H itself is ~2.5-3 W — [CNX Software](https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/); [Jeff Geerling](https://jeffgeerling.com/blog/2026/raspberry-pi-ai-hat-2); [Hailo](https://hailo.ai/?p=26236)
- Pi 4 peak 8 W; Orange Pi 5 Pro (RK3588S) peak 14 W with 8 cores and 9 W with 4 cores. Llamafile used 30-40% less power than Ollama — [arXiv 2511.07425](https://arxiv.org/html/2511.07425v1)
- CIX P1 (Orange Pi 6 Plus) idle ~15-16 W — [wikidocs review](https://wikidocs.net/blog/@jaehong/11690/). The board accepts up to 100 W USB-C PD input — [search summary of CNX/Liliputing coverage](https://www.cnx-software.com/2025/10/15/orange-pi-6-plus-cix-p1-sbc-64gb-lpddr5-45-tops-ai-performance/)
- SpacemiT K3 TDP: 15-25 W — [Wccftech](https://wccftech.com/sipeed-crams-32gb-lpddr5-60-tops-npu-compact-risc-v-board-hits-15-tokens-s-ai-llms/)
- DeepX DX-M1: ~3 W — [CNX Software](https://www.cnx-software.com/2026/03/21/radxa-aicore-dx-m1m-m-2-2242-low-power-ai-module-delivers-25-tops-of-edge-ai-performance-for-just-3w-of-power/)
- Jetson Orin Nano 2 vendor claim: 40% less power for the same performance at 15 W — [NVIDIA Newsroom](https://nvidianews.nvidia.com/news/nvidia-announces-jetson-orin-nano-2-robotics-computer-to-redefine-entry-level-edge-ai). Jetson AGX Thor: 40-130 W — [NVIDIA](https://nvidia.com/en-us/autonomous-machines/embedded-systems/jetson-thor/)
- Peak under LLM load (Geerling): Radxa Dragon Q8B 24.3 W; N150 26.4 W; Mac mini M4 30.1 W; Framework 13 51.1 W; Framework Desktop 133 W; Dell GB10 128.5 W — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks)
- Strix Halo gpt-oss-120b: ~97-98 W single node (community) — [Framework community](https://community.frame.work/t/will-the-ai-max-395-128gb-be-able-to-run-gpt-oss-120b/73280). Framework Desktop 64GB limits: 115 W PL2 / 100 W PL1 — [search summary of Notebookcheck review](https://www.notebookcheck.net/Framework-Desktop-review-Mini-PC-wrapped-in-a-mini-ITX-body.1115803.0.html)
- Tiiny AI Pocket Lab: 65 W envelope (vendor) — [TechRadar](https://www.techradar.com/pro/worlds-smallest-ai-supercomputer-achieves-world-record-with-120b-parameter-llm-support-on-device-what-i-dont-understand-though-is-how-it-does-ota-hardware-upgrades)
- Efficiency ranking (tok/s per peak W on Llama 3.2 3B, from Geerling's data): Mac mini M4 1.37; Pi CM5 + GPU ~0.6-0.83; Dell GB10 0.76; Framework Desktop 0.66; Dragon Q8B 0.51; Pi 500+ 0.43; Pi 5 16GB 0.41; N150 0.34; Pi 5 8GB 0.33 — [geerlingguy/ai-benchmarks](https://github.com/geerlingguy/ai-benchmarks) (ratios computed from its table)

### Inferences
Energy arithmetic below uses the cited watt figures; the duty cycles are my own assumptions.
- **Pi 5 8GB, always on, mostly idle**: 3.5 W × 24 h ≈ 84 Wh/day. Adding 2 h/day of LLM generation at ~12 W: 22 h × 3.5 W + 2 h × 12 W ≈ 77 + 24 ≈ **~100 Wh/day**. Running the LLM continuously at ~12 W ≈ 290 Wh/day.
- **Pi 5 2GB + AI HAT+ 2**: idle ~2.7 W plus the HAT's idle draw (not measured) is roughly 65-80 Wh/day. Under load ~7.5 W, so continuous generation ≈ 180 Wh/day. Lowest-energy LLM option measured, but at lower tok/s.
- **RK3588 board**: ~14 W under load. Idle is not measured here but is reported to be lower than CIX P1's 15-16 W.
- **CIX P1 board (Orange Pi 6 Plus)**: idle ~15.5 W × 24 ≈ **~370 Wh/day before any inference**, about 4-5× a Pi 5. This is a big penalty for off-grid always-on use, despite its far better LLM capability.
- **Jetson Orin Nano Super**: upper bound 25 W × 24 ≈ 600 Wh/day in the max mode. Real idle is unmeasured here, so actual always-on energy is likely far lower.
- **Strix Halo / DGX Spark**: ~100-130 W under load means 1 h of heavy generation ≈ 100-130 Wh, more than a Pi 5 uses in a whole day.
- **Solar sizing example** (assumptions: ~4 peak-sun-hours/day, ~30% system losses): a 100 Wh/day Pi 5 load needs ≈ 100 ÷ (4 × 0.7) ≈ 36 W of panel. Two days of battery autonomy needs ~200 Wh usable, e.g. a 12.8 V 20 Ah LiFePO4 (256 Wh nominal). A 370 Wh/day CIX P1 idle load would need ~130 W of panel and ~750 Wh of battery for the same autonomy. These are rule-of-thumb estimates, not sourced measurements.
- The Mac mini's efficiency under load (1.37 tok/s/W) means it finishes a given generation job with the least energy. For bursty, on-demand use, energy per answer may favor the Mac despite its higher peak draw. For always-on idle, the Pi's ~3 W likely wins, but Mac mini idle power was not measured here.
- Software matters too: Llamafile cut power 30-40% versus Ollama on RK3588 in the academic study, and the CPU governor changes Pi 5 idle by ~2 W (ondemand vs. performance).

### Gaps
- Idle power for the Jetson Orin Nano Super, RK3588 boards (Orange Pi 5 Max/Ultra, ROCK 5B+), N150 mini PCs, Mac mini M4/M6, Strix Halo and DGX Spark: not gathered in this research.
- Measured LLM-load power for the Jetson Orin Nano Super at each power mode (7/15/25 W) and for CIX P1 under load: not found.
- The AI HAT+ 2's idle draw when not inferring: not found.
- Real-world solar/battery LLM deployments with logged energy use: not covered here; other researchers may cover existing projects.
