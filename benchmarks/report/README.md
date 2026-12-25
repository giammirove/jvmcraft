# JVMCraft benchmarks

2026-12-25. Speed relative to another JVM: 1.5× means that JVMCraft is 50 % faster. Means are geometric.

- **1.24×** JVMCraft+JIT: speed relative to HotSpot+JIT: 90 of 98 tests as fast or faster; 1.20× in the first runs, with the warm-up
- **30 % less** JVMCraft+JIT: peak memory compared with HotSpot+JIT: less, or at most 10 % more, in 94 of 98 tests
- **1.14×** JVMCraft(int): speed relative to HotSpot-Xint: 96 of 98 tests as fast or faster
- **5 % less** JVMCraft(int): peak memory compared with HotSpot-Xint: less, or at most 10 % more, in 92 of 98 tests
- **0.86×** JVMCraft(wasm): speed relative to HotSpot+JIT: 42 of 98 tests as fast or faster; 0.41× in the first runs, with the warm-up
- **323 % more** JVMCraft(wasm): peak memory compared with HotSpot+JIT: less, or at most 10 % more, in 19 of 98 tests

## Speed by group

<picture><source media="(prefers-color-scheme: dark)" srcset="images/overview-dark.svg"><img alt="Speed by group: the numbers are in the table below" src="images/overview.svg"></picture>

<details><summary>Numbers</summary>

| Group | HotSpot+JIT, ms in total | HotSpot-Xint, ms in total | JVMCraft+JIT, ms in total | JVMCraft(int), ms in total | JVMCraft(wasm), ms in total | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Micro-benchmarks | 37 | 925 | 34 | 715 | 37 | 1.08× (1.02×–1.09×) | 1.18× (1.15×–1.20×) | 0.80× (0.77×–0.82×) |
| Fields, casts, strings | 24 | 931 | 20 | 828 | 23 | 1.37× (1.36×–1.56×) | 1.22× (1.16×–1.31×) | 1.42× (1.28×–1.43×) |
| Real-world patterns | 17 | 1,213 | 14 | 1,005 | 17 | 1.26× (1.23×–1.28×) | 1.15× (1.12×–1.15×) | 0.99× (0.97×–1.00×) |
| HashMap, step by step | 3 | 282 | 3 | 228 | 5 | 1.01× (1.01×–1.03×) | 1.18× (1.17×–1.18×) | 0.77× (0.74×–0.80×) |
| Game-tick patterns | 78 | 3,310 | 69 | 2,961 | 41 | 1.09× (1.04×–1.10×) | 1.11× (1.08×–1.14×) | 1.41× (1.39×–1.46×) |
| Calls and switches | 119 | 4,694 | 110 | 4,262 | 144 | 1.04× (0.98×–1.05×) | 1.09× (1.09×–1.10×) | 0.73× (0.68×–0.73×) |
| Ristretto: interpreter | 945 | 9,935 | 763 | 8,746 | 996 | 1.48× (1.35×–1.52×) | 1.16× (1.12×–1.20×) | 0.83× (0.66×–1.05×) |
| Ristretto: GC | 611 | 1,671 | 622 | 1,524 | 728 | 1.03× (1.03×–1.07×) | 1.10× (1.06×–1.18×) | 0.82× (0.81×–0.85×) |
| Are We Fast Yet | 219 | 6,368 | 184 | 5,979 | 279 | 1.18× (1.11×–1.22×) | 1.08× (1.07×–1.13×) | 0.76× (0.72×–0.82×) |
| SciMark 2.0 | 74 | 1,726 | 62 | 1,521 | 88 | 1.27× (1.25×–1.31×) | 1.14× (1.14×–1.15×) | 0.90× (0.88×–0.95×) |
| World generation | 252 | 4,031 | 233 | 3,557 | 354 | 1.15× (1.13×–1.16×) | 1.07× (1.07×–1.12×) | 0.71× (0.61×–0.74×) |

</details>

## Peak memory by group

<picture><source media="(prefers-color-scheme: dark)" srcset="images/memory-by-group-dark.svg"><img alt="Peak memory by group: the numbers are in the table below" src="images/memory-by-group.svg"></picture>

<details><summary>Numbers</summary>

| Group | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Micro-benchmarks | 56 | 52 | 53 | 49 | 504 | 5 % less | 6 % less | 800 % more |
| Fields, casts, strings | 145 | 54 | 100 | 52 | 586 | 31 % less | 4 % less | 304 % more |
| Real-world patterns | 132 | 44 | 104 | 43 | 543 | 21 % less | 2 % less | 311 % more |
| HashMap, step by step | 543 | 62 | 220 | 65 | 651 | 59 % less | 5 % more | 20 % more |
| Game-tick patterns | 64 | 61 | 60 | 59 | 509 | 6 % less | 3 % less | 695 % more |
| Calls and switches | 131 | 69 | 77 | 71 | 536 | 41 % less | 3 % more | 309 % more |
| Ristretto: interpreter | 105 | 56 | 74 | 54 | 523 | 30 % less | 4 % less | 398 % more |
| Ristretto: GC | 1,060 | 448 | 319 | 214 | 762 | 70 % less | 52 % less | 28 % less |
| Are We Fast Yet | 173 | 58 | 117 | 59 | 551 | 32 % less | 2 % more | 218 % more |
| SciMark 2.0 | 58 | 43 | 60 | 41 | 506 | 3 % more | 5 % less | 772 % more |
| World generation | 52 | 43 | 51 | 41 | 497 | 2 % less | 5 % less | 856 % more |

</details>

## Tests of each group

<details><summary><b>Micro-benchmarks</b>: 1.08× HotSpot+JIT, 1.18× HotSpot-Xint, 0.80× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/simple-dark.svg"><img alt="Micro-benchmarks: the numbers are in the table below" src="images/simple.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| sum_10M | 2.1 | 50.5 (50.4–50.9) | 1.7 (1.6–1.7) | 43.0 (42.9–43.3) | 4.0 (3.9–4.0) | 1.27× | 1.17× | 0.53× |
| fib_1M | 0.21 | 5.8 (5.8–6.2) | 0.21 | 5.3 (5.3–5.7) | 0.21 | 1.00× | 1.10× | 1.00× |
| array_10Mx1K | 0.59 | 55.7 (55.6–55.8) | 0.57 (0.57–0.58) | 51.6 (50.8–54.8) | 1.2 | 1.03× | 1.08× | 0.50× |
| sort_5K | 16.8 (10.9–17.3) | 262 (262–263) | 15.0 (14.9–15.2) | 207 (204–225) | 11.9 (11.5–12.4) | 1.12× | 1.27× | 1.42× |
| virtual_5M | <0.001 | 78.4 (77.8–79.5) | <0.001 (0–<0.001) | 66.6 (66.3–68.0) | <0.001 | 1.00× | 1.18× | 1.00× |
| arraybox_5M | <0.001 | 30.3 (30.2–30.5) | <0.001 (0–<0.001) | 29.4 (29.0–29.5) | <0.001 | 1.00× | 1.03× | 1.00× |
| str_hash_100K | 15.0 (14.9–15.1) | 150 (148–150) | 15.1 (15.1–15.2) | 140 (139–142) | 15.2 (15.2–15.4) | 0.99× | 1.07× | 0.98× |
| alloc_byte8_10M | 2.2 | 292 (289–295) | 1.7 | 173 (171–174) | 4.7 (4.6–4.9) | 1.29× | 1.69× | 0.47× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/simple-memory-dark.svg"><img alt="Micro-benchmarks: peak memory: the numbers are in the table below" src="images/simple-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| sum_10M | 47 | 43 | 50 | 41 | 498 | 6 % more | 5 % less | 960 % more |
| fib_1M | 54 | 42 | 50 | 41 | 506 | 7 % less | 2 % less | 837 % more |
| array_10Mx1K | 54 | 42 | 58 | 41 | 498 | 7 % more | 2 % less | 822 % more |
| sort_5K | 54 | 43 | 52 | 41 | 501 | 4 % less | 5 % less | 828 % more |
| virtual_5M | 57 | 43 | 51 | 41 | 507 | 11 % less | 5 % less | 789 % more |
| arraybox_5M | 56 | 42 | 51 | 41 | 502 | 9 % less | 2 % less | 796 % more |
| str_hash_100K | 54 | 42 | 50 | 41 | 501 | 7 % less | 2 % less | 828 % more |
| alloc_byte8_10M | 78 | 225 | 68 | 175 | 520 | 13 % less | 22 % less | 567 % more |

</details>

</details>

<details><summary><b>Fields, casts, strings</b>: 1.37× HotSpot+JIT, 1.22× HotSpot-Xint, 1.42× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hot-paths-dark.svg"><img alt="Fields, casts, strings: the numbers are in the table below" src="images/hot-paths.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| field_20M | 4.2 | 191 (190–193) | 4.2 (4.2–4.3) | 203 (200–218) | 4.2 | 1.00× | 0.94× | 1.00× |
| cast_20M | 7.8 | 461 (453–463) | 8.3 | 371 (366–372) | 10.7 (10.6–10.8) | 0.94× | 1.24× | 0.73× |
| concat_only | 1.4 (1.4–1.6) | 188 (184–193) | 0.77 (0.77–0.78) | 184 (183–185) | 1.2 | 1.85× | 1.02× | 1.15× |
| put_prebuilt | 7.7 (7.2–7.9) | 64.3 (61.9–115) | 5.5 (4.8–5.6) | 50.4 (49.8–56.5) | 5.9 (5.8–6.0) | 1.39× | 1.28× | 1.32× |
| get_prebuilt | 2.0 (1.3–2.2) | 21.2 (20.9–24.6) | 1.1 (0.69–1.2) | 16.5 (16.4–16.6) | 0.85 (0.77–0.93) | 1.84× | 1.29× | 2.40× |
| hashCode_only | 0.37 (0.29–0.40) | 5.8 (4.0–7.8) | 0.25 (0.11–0.26) | 3.5 (3.3–3.7) | 0.12 | 1.50× | 1.65× | 3.06× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hot-paths-memory-dark.svg"><img alt="Fields, casts, strings: peak memory: the numbers are in the table below" src="images/hot-paths-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| field_20M | 54 | 42 | 50 | 41 | 498 | 7 % less | 2 % less | 822 % more |
| cast_20M | 54 | 43 | 50 | 41 | 502 | 7 % less | 5 % less | 830 % more |
| concat_only | 482 | 53 | 192 | 51 | 606 | 60 % less | 4 % less | 26 % more |
| put_prebuilt | 1,203 | 69 | 446 | 75 | 922 | 63 % less | 9 % more | 23 % less |
| get_prebuilt | 82 | 69 | 74 | 63 | 558 | 10 % less | 9 % less | 580 % more |
| hashCode_only | 67 | 53 | 62 | 51 | 522 | 7 % less | 4 % less | 679 % more |

</details>

</details>

<details><summary><b>Real-world patterns</b>: 1.26× HotSpot+JIT, 1.15× HotSpot-Xint, 0.99× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/real-dark.svg"><img alt="Real-world patterns: the numbers are in the table below" src="images/real.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hashmap_50K | 2.5 (2.3–2.5) | 152 (150–154) | 2.3 (2.2–2.4) | 120 (119–123) | 3.3 (3.2–3.5) | 1.05× | 1.27× | 0.75× |
| arraylist_1M | 0.64 (0.62–0.69) | 83.2 (82.2–84.2) | 0.68 (0.66–0.70) | 62.4 (61.5–63.2) | 0.82 (0.79–0.84) | 0.94× | 1.33× | 0.78× |
| string_build_50K | 0.32 (0.32–0.33) | 34.0 (33.5–34.3) | 0.33 (0.32–0.33) | 32.2 (32.0–32.5) | 0.42 (0.41–0.43) | 0.99× | 1.05× | 0.77× |
| string_split_50K | 4.2 | 643 (635–648) | 2.0 | 533 (529–562) | 3.1 | 2.13× | 1.21× | 1.36× |
| entity_traverse | 3.8 | 18.8 (18.6–18.9) | 3.3 (3.3–3.4) | 17.7 (17.7–17.8) | 2.8 (2.8–2.9) | 1.13× | 1.06× | 1.32× |
| chunk_fill_500 | 0.12 | 29.3 (28.9–29.5) | 0.093 (0.092–0.093) | 30.4 (30.2–30.6) | 0.12 | 1.32× | 0.96× | 1.02× |
| light_propagate | 0.27 (0.27–0.28) | 25.0 (24.8–25.3) | 0.26 (0.26–0.27) | 25.6 (25.2–28.1) | 0.30 | 1.04× | 0.98× | 0.91× |
| collision_500 | 1.1 | 38.5 (38.1–39.2) | 0.27 (0.26–0.27) | 32.3 (32.1–32.5) | 0.51 (0.50–0.51) | 3.99× | 1.19× | 2.09× |
| registry_100K | 0.20 (0.20–0.21) | 11.1 (11.0–11.2) | 0.24 (0.22–0.26) | 9.0 (8.9–9.1) | 0.29 (0.28–0.33) | 0.85× | 1.23× | 0.70× |
| packet_parse_10K | 4.2 (4.1–4.2) | 178 (173–180) | 4.7 | 142 (142–143) | 5.2 | 0.90× | 1.25× | 0.80× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/real-memory-dark.svg"><img alt="Real-world patterns: peak memory: the numbers are in the table below" src="images/real-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hashmap_50K | 585 | 51 | 204 | 49 | 755 | 65 % less | 4 % less | 29 % more |
| arraylist_1M | 578 | 48 | 197 | 47 | 616 | 66 % less | 2 % less | 7 % more |
| string_build_50K | 450 | 46 | 194 | 47 | 539 | 57 % less | 2 % more | 20 % more |
| string_split_50K | 54 | 42 | 50 | 41 | 497 | 7 % less | 2 % less | 820 % more |
| entity_traverse | 100 | 42 | 96 | 43 | 523 | 4 % less | 2 % more | 423 % more |
| chunk_fill_500 | 134 | 43 | 185 | 41 | 517 | 38 % more | 5 % less | 286 % more |
| light_propagate | 68 | 42 | 66 | 41 | 515 | 3 % less | 2 % less | 657 % more |
| collision_500 | 69 | 43 | 110 | 41 | 521 | 59 % more | 5 % less | 655 % more |
| registry_100K | 59 | 43 | 55 | 41 | 497 | 7 % less | 5 % less | 742 % more |
| packet_parse_10K | 54 | 42 | 53 | 41 | 498 | 2 % less | 2 % less | 822 % more |

</details>

</details>

<details><summary><b>HashMap, step by step</b>: 1.01× HotSpot+JIT, 1.18× HotSpot-Xint, 0.77× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hashmap-dark.svg"><img alt="HashMap, step by step: the numbers are in the table below" src="images/hashmap.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| put_int_50K | 0.55 (0.54–0.59) | 16.5 (16.4–16.7) | 0.71 (0.69–0.74) | 13.7 (13.6–14.9) | 0.94 (0.93–1.0) | 0.77× | 1.20× | 0.58× |
| get_int_50K | 0.13 (0.13–0.16) | 9.4 (9.3–9.8) | 0.12 | 7.9 (7.8–8.1) | 0.14 (0.13–0.15) | 1.14× | 1.18× | 0.98× |
| put_str_50K | 1.6 (1.6–1.7) | 81.3 (79.9–81.8) | 1.6 | 63.7 (62.2–64.1) | 2.2 (2.0–2.2) | 0.99× | 1.28× | 0.74× |
| get_str_50K | 0.87 (0.81–0.90) | 71.4 (70.8–72.0) | 0.78 (0.73–0.82) | 59.0 (58.7–59.4) | 1.2 (1.1–1.4) | 1.12× | 1.21× | 0.74× |
| alloc_50K | 0.081 (0.077–0.089) | 0.94 (0.90–0.95) | 0.074 (0.073–0.075) | 0.96 (0.94–0.99) | 0.12 | 1.09× | 0.99× | 0.65× |
| iface_1M | 0 | 103 (102–103) | 0 | 82.3 (81.3–85.6) | <0.001 (0–<0.001) | 1.00× | 1.25× | 1.00× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hashmap-memory-dark.svg"><img alt="HashMap, step by step: peak memory: the numbers are in the table below" src="images/hashmap-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| put_int_50K | 1,225 | 66 | 547 | 71 | 804 | 55 % less | 8 % more | 34 % less |
| get_int_50K | 765 | 55 | 295 | 55 | 546 | 61 % less | the same | 29 % less |
| put_str_50K | 700 | 52 | 307 | 53 | 851 | 56 % less | 2 % more | 22 % more |
| get_str_50K | 471 | 53 | 200 | 51 | 551 | 58 % less | 4 % less | 17 % more |
| alloc_50K | 1,207 | 99 | 193 | 101 | 723 | 84 % less | 2 % more | 40 % less |
| iface_1M | 69 | 56 | 59 | 73 | 511 | 14 % less | 30 % more | 641 % more |

</details>

</details>

<details><summary><b>Game-tick patterns</b>: 1.09× HotSpot+JIT, 1.11× HotSpot-Xint, 1.41× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/entity-dark.svg"><img alt="Game-tick patterns: the numbers are in the table below" src="images/entity.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| virtual_mega | 43.2 (42.7–43.8) | 944 (943–954) | 39.3 (38.5–41.3) | 787 (776–818) | 17.9 (16.3–18.1) | 1.10× | 1.20× | 2.41× |
| kind_switch | 24.7 (24.4–25.1) | 902 (881–924) | 19.3 (19.1–20.4) | 736 (714–767) | 10.9 (10.8–11.0) | 1.28× | 1.23× | 2.26× |
| iterator_scan | 5.3 (5.3–5.4) | 904 (897–915) | 5.2 (5.2–5.3) | 890 (841–957) | 6.9 (6.9–7.2) | 1.02× | 1.02× | 0.77× |
| foreach_lambda | 5.1 (5.1–5.2) | 560 (555–565) | 5.3 (5.2–5.4) | 548 (539–556) | 5.5 (5.4–5.5) | 0.97× | 1.02× | 0.94× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/entity-memory-dark.svg"><img alt="Game-tick patterns: peak memory: the numbers are in the table below" src="images/entity-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| virtual_mega | 54 | 43 | 53 | 41 | 507 | 2 % less | 5 % less | 839 % more |
| kind_switch | 55 | 42 | 53 | 41 | 498 | 4 % less | 2 % less | 805 % more |
| iterator_scan | 92 | 181 | 78 | 175 | 525 | 15 % less | 3 % less | 471 % more |
| foreach_lambda | 60 | 43 | 59 | 41 | 507 | 2 % less | 5 % less | 745 % more |

</details>

</details>

<details><summary><b>Calls and switches</b>: 1.04× HotSpot+JIT, 1.09× HotSpot-Xint, 0.73× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/calls-dark.svg"><img alt="Calls and switches: the numbers are in the table below" src="images/calls.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ctor_6M | 16.3 (15.7–16.6) | 567 (563–572) | 20.1 (20.0–20.2) | 598 (590–607) | 28.1 (28.0–28.4) | 0.81× | 0.95× | 0.58× |
| lambda_5M | 1.4 | 876 (870–913) | 1.0 (1.0–1.1) | 976 (973–977) | 2.7 | 1.30× | 0.90× | 0.51× |
| concat_1M | 4.3 (4.1–4.5) | 1,211 (1,206–1,227) | 3.9 | 1,151 (1,146–1,162) | 5.9 (5.9–6.0) | 1.10× | 1.05× | 0.72× |
| static_native_10M | 10.8 (10.7–10.9) | 367 (366–370) | 11.5 (11.4–11.6) | 365 (362–368) | 13.1 (13.0–13.2) | 0.94× | 1.00× | 0.83× |
| intrinsics_4M | 7.2 (7.1–7.2) | 1,060 (1,058–1,061) | 7.2 (7.2–7.3) | 629 (624–649) | 7.9 (7.8–8.0) | 0.99× | 1.69× | 0.91× |
| switch_30M | 79.4 (56.5–86.1) | 613 (609–616) | 66.6 (66.2–67.0) | 543 (534–552) | 86.5 (85.4–87.0) | 1.19× | 1.13× | 0.92× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/calls-memory-dark.svg"><img alt="Calls and switches: peak memory: the numbers are in the table below" src="images/calls-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ctor_6M | 1,024 | 179 | 192 | 175 | 616 | 81 % less | 2 % less | 40 % less |
| lambda_5M | 54 | 89 | 54 | 119 | 514 | the same | 34 % more | 852 % more |
| concat_1M | 573 | 89 | 192 | 87 | 595 | 66 % less | 2 % less | 4 % more |
| static_native_10M | 54 | 43 | 46 | 41 | 504 | 15 % less | 5 % less | 833 % more |
| intrinsics_4M | 54 | 42 | 46 | 41 | 501 | 15 % less | 2 % less | 828 % more |
| switch_30M | 54 | 43 | 50 | 41 | 498 | 7 % less | 5 % less | 822 % more |

</details>

</details>

<details><summary><b>Ristretto: interpreter</b>: 1.48× HotSpot+JIT, 1.16× HotSpot-Xint, 0.83× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-dark.svg"><img alt="Ristretto: interpreter: the numbers are in the table below" src="images/ristretto.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| int_arithmetic | 48.8 (48.5–49.6) | 362 (353–368) | 49.5 (48.5–50.2) | 328 (317–369) | 49.5 (48.8–51.2) | 0.98× | 1.10× | 0.98× |
| long_arithmetic | 48.9 (48.5–50.0) | 371 (361–391) | 49.3 (48.8–50.1) | 339 (326–383) | 49.2 (48.4–50.4) | 0.99× | 1.09× | 0.99× |
| float_arithmetic | 73.2 (73.0–74.9) | 361 (353–381) | 73.3 (73.1–74.6) | 330 (318–358) | 74.2 (73.1–75.4) | 1.00× | 1.09× | 0.99× |
| double_arithmetic | 73.6 (73.4–74.5) | 352 (346–363) | 73.5 (73.2–74.7) | 358 (332–388) | 73.7 (73.0–74.9) | 1.00× | 0.98× | 1.00× |
| conversions | 61.3 (60.7–63.4) | 308 (302–336) | 59.8 (58.8–61.9) | 266 (249–294) | 65.6 (63.8–68.2) | 1.03× | 1.16× | 0.94× |
| branch_predictable | 13.4 (10.8–13.8) | 376 (369–396) | 2.5 (2.5–2.6) | 346 (328–366) | 5.0 (4.8–5.8) | 5.30× | 1.09× | 2.67× |
| branch_random | 9.9 (9.4–10.2) | 346 (328–357) | 2.9 (2.8–3.1) | 283 (265–312) | 8.0 (5.4–11.0) | 3.44× | 1.22× | 1.23× |
| tableswitch | 12.7 (12.6–13.4) | 331 (327–341) | 11.1 (10.8–12.1) | 306 (295–326) | 12.4 (11.5–15.6) | 1.14× | 1.08× | 1.02× |
| lookupswitch | 11.1 (10.8–11.3) | 335 (325–361) | 10.7 (10.3–11.5) | 240 (232–257) | 12.9 (12.4–18.0) | 1.04× | 1.39× | 0.86× |
| static_call | 20.7 (18.9–22.0) | 324 (319–363) | 19.1 (18.8–21.3) | 325 (294–354) | 19.3 (18.9–19.9) | 1.09× | 1.00× | 1.07× |
| virtual_call | 23.6 (7.4–23.9) | 322 (316–366) | 7.9 (7.6–8.6) | 323 (301–355) | 9.5 (8.8–10.1) | 2.97× | 0.99× | 2.49× |
| interface_call | 19.4 (7.0–34.0) | 345 (338–372) | 8.0 (7.8–8.7) | 332 (314–373) | 9.4 (8.8–10.5) | 2.42× | 1.04× | 2.07× |
| recursion | 21.6 (21.2–23.6) | 347 (330–363) | 21.9 (21.0–23.1) | 305 (293–349) | 30.4 (28.0–33.3) | 0.99× | 1.14× | 0.71× |
| array_sequential | 3.2 (3.1–3.4) | 313 (309–348) | 3.2 (3.0–3.3) | 302 (292–322) | 6.4 (5.9–6.5) | 1.00× | 1.04× | 0.49× |
| array_random | 10.4 (10.2–11.5) | 325 (320–346) | 11.7 (11.1–12.8) | 322 (307–355) | 18.9 (17.6–20.4) | 0.89× | 1.01× | 0.55× |
| object_fields | 13.8 (13.6–15.0) | 318 (313–350) | 14.1 (13.9–14.9) | 307 (284–335) | 14.2 (13.7–14.7) | 0.97× | 1.03× | 0.97× |
| allocate_objects | 40.5 (25.6–43.8) | 324 (314–354) | 22.1 (19.7–24.1) | 337 (321–370) | 27.8 (26.4–29.7) | 1.83× | 0.96× | 1.46× |
| allocate_arrays | 10.2 (10.1–10.8) | 361 (347–393) | 7.0 (6.8–7.9) | 370 (351–398) | 12.3 (10.4–14.7) | 1.45× | 0.98× | 0.83× |
| exception_reused | 0.011 (0.010–0.011) | 341 (334–386) | 0.0026 (0.0026–0.0028) | 125 (120–133) | 0.85 (0.0032–1.8) | 4.02× | 2.72× | 0.01× |
| exception_fresh | 182 (181–214) | 377 (358–400) | 149 (142–157) | 176 (165–193) | 270 (253–299) | 1.22× | 2.14× | 0.67× |
| monitor | 35.6 (35.0–36.8) | 352 (346–390) | 35.4 (34.7–37.3) | 377 (356–400) | 39.7 (37.6–40.9) | 1.00× | 0.93× | 0.90× |
| string_scan | 9.2 (9.1–10.4) | 350 (341–376) | 2.2 (2.1–2.3) | 304 (287–344) | 10.9 (2.2–21.4) | 4.22× | 1.15× | 0.84× |
| string_builder | 12.3 (12.0–13.1) | 360 (353–380) | 11.5 (11.2–14.1) | 363 (332–392) | 14.2 (13.8–21.2) | 1.07× | 0.99× | 0.87× |
| arraycopy | 146 (79.0–155) | 355 (340–371) | 79.8 (76.5–84.0) | 182 (176–205) | 96.0 (90.6–106) | 1.83× | 1.96× | 1.52× |
| array_sort | 7.5 (7.5–8.2) | 351 (339–373) | 7.9 (7.8–8.3) | 346 (332–395) | 21.7 (20.4–23.7) | 0.95× | 1.02× | 0.35× |
| hashmap | 8.3 (8.0–8.7) | 349 (339–377) | 5.9 (5.8–7.1) | 298 (272–322) | 8.8 (7.4–10.6) | 1.40× | 1.17× | 0.94× |
| arraylist | 8.4 (7.3–8.9) | 331 (318–372) | 6.8 (5.9–7.1) | 267 (254–311) | 10.6 (10.1–26.8) | 1.23× | 1.24× | 0.79× |
| sieve | 14.7 (13.4–15.4) | 344 (341–360) | 15.2 (15.1–15.4) | 322 (309–346) | 19.8 (19.5–21.7) | 0.96× | 1.07× | 0.74× |
| matrix_multiply | 4.4 (4.2–5.0) | 304 (299–344) | 1.3 (1.2–1.5) | 268 (258–300) | 5.2 (2.4–9.7) | 3.34× | 1.14× | 0.86× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-memory-dark.svg"><img alt="Ristretto: interpreter: peak memory: the numbers are in the table below" src="images/ristretto-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| int_arithmetic | 58 | 43 | 51 | 41 | 502 | 12 % less | 5 % less | 766 % more |
| long_arithmetic | 58 | 42 | 51 | 41 | 497 | 12 % less | 2 % less | 757 % more |
| float_arithmetic | 58 | 43 | 52 | 41 | 502 | 10 % less | 5 % less | 766 % more |
| double_arithmetic | 54 | 42 | 51 | 41 | 506 | 6 % less | 2 % less | 837 % more |
| conversions | 58 | 43 | 52 | 41 | 496 | 10 % less | 5 % less | 755 % more |
| branch_predictable | 54 | 43 | 51 | 41 | 505 | 6 % less | 5 % less | 835 % more |
| branch_random | 50 | 43 | 51 | 41 | 503 | 2 % more | 5 % less | 906 % more |
| tableswitch | 54 | 43 | 52 | 41 | 500 | 4 % less | 5 % less | 826 % more |
| lookupswitch | 58 | 42 | 51 | 41 | 500 | 12 % less | 2 % less | 762 % more |
| static_call | 50 | 42 | 52 | 41 | 497 | 4 % more | 2 % less | 894 % more |
| virtual_call | 54 | 42 | 52 | 41 | 503 | 4 % less | 2 % less | 831 % more |
| interface_call | 50 | 42 | 51 | 41 | 493 | 2 % more | 2 % less | 886 % more |
| recursion | 54 | 42 | 51 | 41 | 501 | 6 % less | 2 % less | 828 % more |
| array_sequential | 58 | 43 | 52 | 41 | 503 | 10 % less | 5 % less | 767 % more |
| array_random | 56 | 45 | 51 | 41 | 481 | 9 % less | 9 % less | 759 % more |
| object_fields | 50 | 43 | 51 | 41 | 499 | 2 % more | 5 % less | 898 % more |
| allocate_objects | 624 | 215 | 192 | 175 | 578 | 69 % less | 19 % less | 7 % less |
| allocate_arrays | 894 | 117 | 193 | 161 | 643 | 78 % less | 38 % more | 28 % less |
| exception_reused | 54 | 42 | 52 | 41 | 494 | 4 % less | 2 % less | 815 % more |
| exception_fresh | 349 | 271 | 190 | 175 | 522 | 46 % less | 35 % less | 50 % more |
| monitor | 56 | 43 | 52 | 41 | 502 | 7 % less | 5 % less | 796 % more |
| string_scan | 54 | 42 | 51 | 41 | 509 | 6 % less | 2 % less | 843 % more |
| string_builder | 801 | 155 | 194 | 177 | 701 | 76 % less | 14 % more | 12 % less |
| arraycopy | 50 | 42 | 52 | 41 | 492 | 4 % more | 2 % less | 884 % more |
| array_sort | 351 | 51 | 191 | 51 | 528 | 46 % less | the same | 50 % more |
| hashmap | 718 | 89 | 195 | 93 | 632 | 73 % less | 4 % more | 12 % less |
| arraylist | 922 | 89 | 194 | 99 | 613 | 79 % less | 11 % more | 34 % less |
| sieve | 352 | 59 | 188 | 59 | 529 | 47 % less | the same | 50 % more |
| matrix_multiply | 60 | 42 | 52 | 41 | 497 | 13 % less | 2 % less | 728 % more |

</details>

</details>

<details><summary><b>Ristretto: GC</b>: 1.03× HotSpot+JIT, 1.10× HotSpot-Xint, 0.82× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-gc-dark.svg"><img alt="Ristretto: GC: the numbers are in the table below" src="images/ristretto-gc.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| allocation | 51.5 (51.0–52.1) | 276 (268–299) | 51.9 (51.0–52.9) | 249 (247–257) | 59.7 (58.2–62.3) | 0.99× | 1.11× | 0.86× |
| roots | 17.8 (17.5–22.3) | 358 (347–389) | 13.3 (12.7–13.6) | 370 (364–374) | 23.7 (23.0–24.5) | 1.34× | 0.97× | 0.75× |
| mixed | 175 (166–177) | 349 (319–393) | 160 (158–161) | 290 (286–297) | 189 (186–193) | 1.10× | 1.21× | 0.93× |
| reference_array | 240 (239–242) | 309 (309–322) | 245 (243–246) | 292 (284–297) | 264 (262–266) | 0.98× | 1.06× | 0.91× |
| fragmentation | 126 (126–127) | 377 (324–417) | 152 (151–153) | 323 (316–329) | 192 (191–195) | 0.83× | 1.17× | 0.66× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-gc-memory-dark.svg"><img alt="Ristretto: GC: peak memory: the numbers are in the table below" src="images/ristretto-gc-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| allocation | 820 | 335 | 190 | 177 | 727 | 77 % less | 47 % less | 11 % less |
| roots | 1,053 | 195 | 251 | 175 | 717 | 76 % less | 10 % less | 32 % less |
| mixed | 958 | 504 | 197 | 183 | 639 | 79 % less | 64 % less | 33 % less |
| reference_array | 916 | 624 | 190 | 181 | 769 | 79 % less | 71 % less | 16 % less |
| fragmentation | 1,766 | 875 | 1,843 | 435 | 1,005 | 4 % more | 50 % less | 43 % less |

</details>

</details>

<details><summary><b>Are We Fast Yet</b>: 1.18× HotSpot+JIT, 1.08× HotSpot-Xint, 0.76× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/awfy-dark.svg"><img alt="Are We Fast Yet: the numbers are in the table below" src="images/awfy.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bounce | 10.1 (9.4–10.9) | 383 (359–409) | 9.6 (9.3–10.3) | 341 (338–342) | 17.2 (15.2–18.3) | 1.04× | 1.12× | 0.59× |
| List | 9.6 (9.2–10.3) | 418 (416–432) | 9.7 (9.4–9.9) | 420 (416–425) | 16.0 (14.7–16.3) | 1.00× | 1.00× | 0.60× |
| Mandelbrot | 24.7 (24.3–26.8) | 226 (222–239) | 27.5 (27.4–27.9) | 169 (167–170) | 25.4 (25.0–26.6) | 0.90× | 1.34× | 0.97× |
| NBody | 11.3 (11.2–11.9) | 871 (820–943) | 10.5 (10.4–10.6) | 840 (820–856) | 12.5 (12.4–12.8) | 1.07× | 1.04× | 0.90× |
| Permute | 21.3 (20.9–21.8) | 381 (375–389) | 15.0 (15.0–15.5) | 344 (341–347) | 29.6 (29.2–30.1) | 1.42× | 1.11× | 0.72× |
| Queens | 17.2 (17.1–18.0) | 396 (388–456) | 12.4 (12.3–12.7) | 376 (373–380) | 22.5 (22.2–23.0) | 1.38× | 1.05× | 0.77× |
| Sieve | 20.3 (20.1–20.8) | 349 (343–359) | 16.6 (16.4–16.9) | 362 (357–367) | 27.8 (27.1–28.2) | 1.22× | 0.96× | 0.73× |
| Storage | 25.3 (20.9–29.2) | 370 (356–424) | 10.9 (10.0–23.1) | 353 (345–360) | 16.1 (13.6–17.4) | 2.32× | 1.05× | 1.57× |
| Towers | 10.8 (10.6–12.2) | 416 (410–425) | 10.7 (10.3–10.8) | 396 (395–399) | 15.8 (15.7–16.4) | 1.01× | 1.05× | 0.68× |
| CD | 9.8 (9.6–10.0) | 273 (263–286) | 9.9 (9.8–10.1) | 243 (240–246) | 16.0 (15.7–16.3) | 0.99× | 1.12× | 0.61× |
| DeltaBlue | 7.3 (6.9–7.6) | 307 (304–361) | 7.1 (7.1–7.8) | 302 (300–303) | 21.0 (15.3–29.3) | 1.02× | 1.02× | 0.35× |
| Havlak | 27.3 (26.6–27.6) | 1,181 (1,179–1,192) | 25.3 (25.1–25.5) | 1,160 (1,152–1,176) | 34.3 (32.3–35.7) | 1.08× | 1.02× | 0.80× |
| Json | 13.9 (13.2–14.7) | 397 (394–408) | 8.3 (8.2–8.5) | 346 (341–349) | 13.4 (13.4–13.6) | 1.68× | 1.15× | 1.03× |
| Richards | 10.5 (10.4–10.8) | 399 (392–437) | 10.2 (10.1–10.3) | 328 (324–329) | 11.7 (9.3–14.0) | 1.03× | 1.22× | 0.90× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/awfy-memory-dark.svg"><img alt="Are We Fast Yet: peak memory: the numbers are in the table below" src="images/awfy-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bounce | 335 | 47 | 187 | 47 | 528 | 44 % less | the same | 58 % more |
| List | 100 | 43 | 92 | 43 | 520 | 8 % less | the same | 420 % more |
| Mandelbrot | 54 | 43 | 52 | 43 | 498 | 4 % less | the same | 822 % more |
| NBody | 55 | 43 | 53 | 43 | 506 | 4 % less | the same | 820 % more |
| Permute | 58 | 42 | 54 | 43 | 511 | 7 % less | 2 % more | 781 % more |
| Queens | 103 | 45 | 185 | 43 | 525 | 80 % more | 4 % less | 410 % more |
| Sieve | 347 | 55 | 187 | 55 | 523 | 46 % less | the same | 51 % more |
| Storage | 569 | 99 | 193 | 139 | 602 | 66 % less | 40 % more | 6 % more |
| Towers | 68 | 42 | 63 | 43 | 514 | 7 % less | 2 % more | 656 % more |
| CD | 353 | 83 | 194 | 76 | 547 | 45 % less | 8 % less | 55 % more |
| DeltaBlue | 371 | 59 | 197 | 58 | 603 | 47 % less | 2 % less | 63 % more |
| Havlak | 762 | 177 | 203 | 178 | 734 | 73 % less | 1 % more | 4 % less |
| Json | 471 | 78 | 204 | 73 | 627 | 57 % less | 6 % less | 33 % more |
| Richards | 57 | 43 | 55 | 44 | 524 | 4 % less | 2 % more | 819 % more |

</details>

</details>

<details><summary><b>SciMark 2.0</b>: 1.27× HotSpot+JIT, 1.14× HotSpot-Xint, 0.90× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/scimark-dark.svg"><img alt="SciMark 2.0: the numbers are in the table below" src="images/scimark.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| FFT | 11.4 (11.3–11.8) | 345 (340–349) | 11.1 (10.9–11.4) | 278 (274–280) | 12.5 (12.4–12.5) | 1.03× | 1.24× | 0.92× |
| SOR | 28.1 (27.8–28.4) | 341 (337–345) | 28.1 (28.0–28.2) | 266 (264–268) | 31.9 (30.4–32.0) | 1.00× | 1.28× | 0.88× |
| MonteCarlo | 7.3 (7.1–7.5) | 385 (381–390) | 6.9 (6.8–7.0) | 396 (392–400) | 8.5 (8.4–8.5) | 1.06× | 0.97× | 0.86× |
| SparseMatMult | 18.7 (18.6–18.9) | 396 (390–401) | 11.7 (11.6–11.9) | 333 (330–334) | 28.4 (23.9–31.2) | 1.60× | 1.19× | 0.66× |
| LU | 8.4 (7.7–8.6) | 260 (258–262) | 4.4 (4.3–4.4) | 248 (245–252) | 6.5 (6.4–6.5) | 1.92× | 1.05× | 1.30× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/scimark-memory-dark.svg"><img alt="SciMark 2.0: peak memory: the numbers are in the table below" src="images/scimark-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| FFT | 51 | 43 | 54 | 41 | 508 | 6 % more | 5 % less | 896 % more |
| SOR | 51 | 43 | 55 | 41 | 506 | 8 % more | 5 % less | 892 % more |
| MonteCarlo | 55 | 43 | 51 | 41 | 495 | 7 % less | 5 % less | 800 % more |
| SparseMatMult | 61 | 43 | 59 | 41 | 506 | 3 % less | 5 % less | 730 % more |
| LU | 75 | 43 | 88 | 41 | 517 | 17 % more | 5 % less | 589 % more |

</details>

</details>

<details><summary><b>World generation</b>: 1.15× HotSpot+JIT, 1.07× HotSpot-Xint, 0.71× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/worldgen-dark.svg"><img alt="World generation: the numbers are in the table below" src="images/worldgen.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| noise_2M | 51.7 (50.9–53.2) | 1,351 (1,346–1,357) | 60.8 (60.2–61.5) | 1,203 (1,195–1,208) | 68.6 (64.8–72.3) | 0.85× | 1.12× | 0.75× |
| octave_200K | 79.4 (78.9–81.0) | 1,208 (1,203–1,305) | 61.0 (59.9–61.9) | 1,065 (1,055–1,071) | 111 (103–119) | 1.30× | 1.13× | 0.71× |
| binsearch_5M | 42.7 (41.4–43.6) | 732 (728–789) | 38.7 (38.4–38.8) | 640 (637–642) | 77.0 (68.2–139) | 1.10× | 1.14× | 0.55× |
| distance_3M | 66.0 (64.3–66.9) | 178 (177–181) | 64.8 (64.6–65.0) | 271 (268–273) | 81.6 (81.3–81.8) | 1.02× | 0.66× | 0.81× |
| blockpos_10M | 12.3 (12.0–12.4) | 561 (559–567) | 7.7 | 378 (377–379) | 16.1 (16.1–16.2) | 1.59× | 1.49× | 0.76× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/worldgen-memory-dark.svg"><img alt="World generation: peak memory: the numbers are in the table below" src="images/worldgen-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| noise_2M | 48 | 42 | 51 | 41 | 504 | 6 % more | 2 % less | 950 % more |
| octave_200K | 48 | 43 | 50 | 41 | 500 | 4 % more | 5 % less | 942 % more |
| binsearch_5M | 54 | 43 | 50 | 41 | 498 | 7 % less | 5 % less | 822 % more |
| distance_3M | 54 | 43 | 51 | 41 | 488 | 6 % less | 5 % less | 804 % more |
| blockpos_10M | 54 | 43 | 51 | 41 | 493 | 6 % less | 5 % less | 813 % more |

</details>

</details>

## What ran

|  |  |
| --- | --- |
| Machine | `Intel(R) Core(TM) Ultra 7 155H, 22 threads, Linux` |
| JDK | `25.0.2+10-69 (HotSpot, and the class library of both)` |
| JVMCraft | `commit d09d8e2, features default, jit` |
| CPUs | `12 of them: 0,1,2,3,4,5,6,7,8,9,10,11` |
| HotSpot+JIT | `java` |
| HotSpot-Xint | `java -Xint` |
| JVMCraft+JIT | `jvmcraft` |
| JVMCraft(int) | `jvmcraft -Xint` |
| JVMCraft(wasm) | `node jvmcraft.js` |
| Node | `v24.19.0` |
| Times | `each at least 100 ms per test; with compilers the second half of the runs in 3 s, with interpreters a single run` |
| Rounds | `4, and their median; each with the tests in another order, and the JVMs take turns in being the first` |
| Peak memory | `of a process for each test, after a second, with interpreters after a single run` |

## Earlier reports

- [2026-12-24-7e6d184](history/2026-12-24-7e6d184.json): 1.24× JVMCraft+JIT: speed relative to HotSpot+JIT; 29 % less JVMCraft+JIT: peak memory compared with HotSpot+JIT

Made by `benchmarks/bench.py`.
