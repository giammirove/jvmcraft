# JVMCraft benchmarks

2026-12-26. Speed relative to another JVM: 1.5× means that JVMCraft is 50 % faster. Means are geometric.

- **1.25×** JVMCraft+JIT: speed relative to HotSpot+JIT: 89 of 98 tests as fast or faster; 1.25× in the first runs, with the warm-up
- **29 % less** JVMCraft+JIT: peak memory compared with HotSpot+JIT: less, or at most 10 % more, in 96 of 98 tests
- **1.10×** JVMCraft(int): speed relative to HotSpot-Xint: 76 of 98 tests as fast or faster
- **11 % less** JVMCraft(int): peak memory compared with HotSpot-Xint: less, or at most 10 % more, in 93 of 98 tests
- **0.91×** JVMCraft(wasm): speed relative to HotSpot+JIT: 48 of 98 tests as fast or faster; 0.38× in the first runs, with the warm-up
- **331 % more** JVMCraft(wasm): peak memory compared with HotSpot+JIT: less, or at most 10 % more, in 13 of 98 tests

## Speed by group

<picture><source media="(prefers-color-scheme: dark)" srcset="images/overview-dark.svg"><img alt="Speed by group: the numbers are in the table below" src="images/overview.svg"></picture>

<details><summary>Numbers</summary>

| Group | HotSpot+JIT, ms in total | HotSpot-Xint, ms in total | JVMCraft+JIT, ms in total | JVMCraft(int), ms in total | JVMCraft(wasm), ms in total | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Micro-benchmarks | 47 | 1,330 | 48 | 1,255 | 60 | 1.02× (0.88×–1.31×) | 0.95× (0.76×–1.16×) | 0.71× (0.68×–0.84×) |
| Fields, casts, strings | 40 | 1,568 | 37 | 1,387 | 42 | 1.17× (1.04×–1.29×) | 1.42× (1.02×–1.58×) | 1.25× (1.00×–1.37×) |
| Real-world patterns | 36 | 2,411 | 25 | 2,065 | 33 | 1.51× (1.24×–1.66×) | 1.19× (0.94×–1.47×) | 1.04× (0.94×–1.12×) |
| HashMap, step by step | 7 | 658 | 8 | 456 | 9 | 0.96× (0.85×–1.18×) | 1.32× (1.12×–1.32×) | 0.83× (0.79×–1.06×) |
| Game-tick patterns | 180 | 6,230 | 144 | 5,263 | 80 | 1.18× (0.56×–1.48×) | 1.17× (1.07×–1.31×) | 1.70× (0.95×–2.16×) |
| Calls and switches | 245 | 10,973 | 196 | 8,062 | 258 | 1.19× (0.99×–1.34×) | 1.31× (1.08×–1.82×) | 0.83× (0.52×–0.95×) |
| Ristretto: interpreter | 1,671 | 19,803 | 1,411 | 19,169 | 2,081 | 1.47× (1.31×–1.71×) | 1.05× (1.03×–1.14×) | 1.06× (0.98×–1.02×) |
| Ristretto: GC | 1,197 | 3,671 | 1,200 | 3,141 | 1,407 | 1.05× (1.03×–1.10×) | 1.17× (0.71×–1.43×) | 0.84× (0.73×–1.01×) |
| Are We Fast Yet | 405 | 10,921 | 347 | 11,494 | 605 | 1.15× (0.88×–1.47×) | 0.95× (0.68×–1.12×) | 0.68× (0.56×–0.81×) |
| SciMark 2.0 | 122 | 2,793 | 98 | 2,760 | 174 | 1.28× (1.17×–1.43×) | 1.02× (0.90×–1.23×) | 0.72× (0.48×–1.12×) |
| World generation | 340 | 5,727 | 333 | 5,141 | 548 | 1.09× (0.98×–1.14×) | 1.06× (0.96×–1.34×) | 0.64× (0.58×–0.70×) |

</details>

## Peak memory by group

<picture><source media="(prefers-color-scheme: dark)" srcset="images/memory-by-group-dark.svg"><img alt="Peak memory by group: the numbers are in the table below" src="images/memory-by-group.svg"></picture>

<details><summary>Numbers</summary>

| Group | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Micro-benchmarks | 59 | 51 | 51 | 48 | 487 | 14 % less | 6 % less | 725 % more |
| Fields, casts, strings | 134 | 55 | 88 | 49 | 539 | 34 % less | 11 % less | 302 % more |
| Real-world patterns | 116 | 45 | 95 | 41 | 519 | 18 % less | 9 % less | 347 % more |
| HashMap, step by step | 373 | 60 | 186 | 54 | 612 | 50 % less | 10 % less | 64 % more |
| Game-tick patterns | 65 | 63 | 56 | 58 | 482 | 14 % less | 8 % less | 642 % more |
| Calls and switches | 126 | 73 | 78 | 69 | 524 | 38 % less | 5 % less | 316 % more |
| Ristretto: interpreter | 104 | 57 | 73 | 53 | 506 | 30 % less | 7 % less | 387 % more |
| Ristretto: GC | 809 | 439 | 355 | 211 | 695 | 56 % less | 52 % less | 14 % less |
| Are We Fast Yet | 153 | 59 | 107 | 55 | 519 | 30 % less | 7 % less | 239 % more |
| SciMark 2.0 | 60 | 44 | 55 | 40 | 484 | 8 % less | 9 % less | 707 % more |
| World generation | 55 | 44 | 50 | 40 | 479 | 9 % less | 9 % less | 771 % more |

</details>

## Tests of each group

<details><summary><b>Micro-benchmarks</b>: 1.02× HotSpot+JIT, 0.95× HotSpot-Xint, 0.71× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/simple-dark.svg"><img alt="Micro-benchmarks: the numbers are in the table below" src="images/simple.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| sum_10M | 2.6 (2.6–3.1) | 66.4 (61.6–75.5) | 2.4 (2.0–2.8) | 73.4 (54.2–86.0) | 5.9 (4.6–5.9) | 1.09× | 0.90× | 0.44× |
| fib_1M | 0.27 (0.27–0.30) | 7.5 (7.0–8.0) | 0.27 (0.25–0.35) | 8.9 (7.6–11.4) | 0.28 (0.26–0.30) | 1.00× | 0.85× | 0.99× |
| array_10Mx1K | 0.79 (0.71–0.95) | 69.1 (67.3–79.8) | 0.82 (0.69–0.92) | 73.2 (70.8–102) | 1.8 (1.4–1.8) | 0.96× | 0.94× | 0.45× |
| sort_5K | 21.9 (21.6–24.9) | 341 (330–355) | 21.9 (18.6–31.2) | 403 (300–445) | 25.4 (15.4–32.8) | 1.00× | 0.85× | 0.86× |
| virtual_5M | <0.001 | 109 (103–112) | <0.001 (0–<0.001) | 140 (101–150) | <0.001 (0–<0.001) | 1.00× | 0.77× | 1.00× |
| arraybox_5M | <0.001 | 38.2 (37.0–42.2) | <0.001 | 40.3 (34.1–61.1) | <0.001 (0–<0.001) | 1.00× | 0.95× | 1.00× |
| str_hash_100K | 18.8 (17.8–22.1) | 191 (179–199) | 19.8 (18.2–21.7) | 216 (187–281) | 20.4 (18.1–21.0) | 0.95× | 0.88× | 0.92× |
| alloc_byte8_10M | 2.7 (2.6–4.3) | 509 (398–598) | 2.4 (2.0–2.8) | 299 (245–352) | 6.5 (6.0–6.9) | 1.15× | 1.70× | 0.42× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/simple-memory-dark.svg"><img alt="Micro-benchmarks: peak memory: the numbers are in the table below" src="images/simple-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| sum_10M | 55 | 44 | 49 | 40 | 488 | 11 % less | 9 % less | 787 % more |
| fib_1M | 55 | 44 | 49 | 40 | 485 | 11 % less | 9 % less | 782 % more |
| array_10Mx1K | 59 | 46 | 53 | 40 | 481 | 10 % less | 13 % less | 715 % more |
| sort_5K | 56 | 44 | 49 | 40 | 481 | 12 % less | 9 % less | 759 % more |
| virtual_5M | 58 | 44 | 50 | 40 | 490 | 14 % less | 9 % less | 745 % more |
| arraybox_5M | 59 | 44 | 50 | 40 | 483 | 15 % less | 9 % less | 719 % more |
| str_hash_100K | 55 | 43 | 49 | 40 | 484 | 11 % less | 7 % less | 780 % more |
| alloc_byte8_10M | 73 | 138 | 63 | 172 | 505 | 14 % less | 25 % more | 592 % more |

</details>

</details>

<details><summary><b>Fields, casts, strings</b>: 1.17× HotSpot+JIT, 1.42× HotSpot-Xint, 1.25× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hot-paths-dark.svg"><img alt="Fields, casts, strings: the numbers are in the table below" src="images/hot-paths.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| field_20M | 5.6 (5.6–5.7) | 340 (298–362) | 5.7 (5.5–6.1) | 347 (299–472) | 5.8 (5.4–7.0) | 0.99× | 0.98× | 0.97× |
| cast_20M | 10.6 (9.7–10.9) | 738 (690–958) | 13.1 (12.0–17.2) | 620 (573–648) | 17.5 (16.4–24.6) | 0.81× | 1.19× | 0.60× |
| concat_only | 2.4 (2.3–2.8) | 322 (294–340) | 1.7 (1.1–1.8) | 307 (297–318) | 2.4 (2.1–3.6) | 1.44× | 1.05× | 1.00× |
| put_prebuilt | 15.1 (13.2–16.6) | 110 (79.0–192) | 11.9 (11.2–13.1) | 80.0 (75.3–91.2) | 13.2 (10.1–17.0) | 1.27× | 1.37× | 1.14× |
| get_prebuilt | 5.1 (3.0–5.4) | 36.8 (27.9–42.5) | 3.7 (3.1–5.3) | 26.8 (23.5–29.7) | 2.8 (2.1–3.3) | 1.36× | 1.37× | 1.78× |
| hashCode_only | 1.4 (0.99–1.6) | 20.9 (5.3–35.0) | 1.1 (0.84–1.2) | 5.9 (4.7–6.8) | 0.43 (0.37–1.0) | 1.32× | 3.56× | 3.27× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hot-paths-memory-dark.svg"><img alt="Fields, casts, strings: peak memory: the numbers are in the table below" src="images/hot-paths-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| field_20M | 54 | 44 | 49 | 40 | 482 | 9 % less | 9 % less | 793 % more |
| cast_20M | 57 | 44 | 49 | 40 | 484 | 14 % less | 9 % less | 749 % more |
| concat_only | 451 | 54 | 188 | 48 | 595 | 58 % less | 11 % less | 32 % more |
| put_prebuilt | 737 | 69 | 256 | 60 | 657 | 65 % less | 13 % less | 11 % less |
| get_prebuilt | 84 | 70 | 70 | 60 | 529 | 17 % less | 14 % less | 530 % more |
| hashCode_only | 66 | 54 | 59 | 50 | 508 | 11 % less | 7 % less | 670 % more |

</details>

</details>

<details><summary><b>Real-world patterns</b>: 1.51× HotSpot+JIT, 1.19× HotSpot-Xint, 1.04× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/real-dark.svg"><img alt="Real-world patterns: the numbers are in the table below" src="images/real.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hashmap_50K | 5.5 (4.8–6.9) | 371 (258–427) | 4.4 (3.9–4.7) | 232 (188–345) | 8.6 (5.4–11.5) | 1.25× | 1.60× | 0.64× |
| arraylist_1M | 1.4 (1.3–1.5) | 140 (101–245) | 1.4 (1.2–1.6) | 128 (93.0–185) | 1.8 (1.6–2.3) | 0.97× | 1.10× | 0.79× |
| string_build_50K | 0.56 (0.51–0.74) | 75.3 (51.1–102) | 0.54 (0.50–0.61) | 72.0 (44.9–87.1) | 0.90 (0.69–1.0) | 1.04× | 1.05× | 0.63× |
| string_split_50K | 9.1 (7.6–10.4) | 1,246 (944–1,565) | 3.5 (2.8–4.3) | 1,138 (832–1,364) | 5.4 (5.0–7.4) | 2.58× | 1.09× | 1.70× |
| entity_traverse | 6.9 (6.1–7.4) | 33.0 (25.5–53.0) | 5.0 (4.9–5.4) | 34.9 (30.5–40.1) | 5.1 (4.9–5.7) | 1.39× | 0.94× | 1.35× |
| chunk_fill_500 | 0.21 (0.16–0.29) | 59.7 (39.8–87.7) | 0.13 (0.12–0.17) | 54.7 (44.7–65.2) | 0.19 (0.17–0.22) | 1.63× | 1.09× | 1.11× |
| light_propagate | 0.59 (0.49–0.76) | 60.8 (40.6–69.0) | 0.41 (0.36–0.49) | 41.5 (39.3–50.2) | 0.64 (0.56–0.68) | 1.44× | 1.47× | 0.92× |
| collision_500 | 2.3 (1.8–2.5) | 62.0 (49.5–73.6) | 0.49 (0.46–0.50) | 56.7 (51.7–58.1) | 0.94 (0.85–1.2) | 4.71× | 1.09× | 2.45× |
| registry_100K | 0.45 (0.35–0.58) | 20.4 (18.1–25.4) | 0.41 (0.34–0.51) | 14.5 (13.7–18.5) | 0.55 (0.52–0.81) | 1.08× | 1.41× | 0.82× |
| packet_parse_10K | 9.3 (7.5–10.0) | 343 (257–470) | 8.2 (7.3–8.5) | 292 (213–381) | 9.2 (7.7–10.3) | 1.14× | 1.17× | 1.02× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/real-memory-dark.svg"><img alt="Real-world patterns: peak memory: the numbers are in the table below" src="images/real-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hashmap_50K | 458 | 52 | 197 | 46 | 654 | 57 % less | 12 % less | 43 % more |
| arraylist_1M | 350 | 45 | 195 | 44 | 598 | 44 % less | 2 % less | 71 % more |
| string_build_50K | 451 | 48 | 191 | 42 | 523 | 58 % less | 12 % less | 16 % more |
| string_split_50K | 55 | 44 | 50 | 40 | 484 | 9 % less | 9 % less | 780 % more |
| entity_traverse | 89 | 43 | 79 | 40 | 501 | 11 % less | 7 % less | 463 % more |
| chunk_fill_500 | 105 | 44 | 172 | 39 | 501 | 64 % more | 11 % less | 377 % more |
| light_propagate | 61 | 44 | 59 | 39 | 492 | 3 % less | 11 % less | 707 % more |
| collision_500 | 63 | 43 | 81 | 40 | 500 | 29 % more | 7 % less | 694 % more |
| registry_100K | 57 | 44 | 52 | 40 | 481 | 9 % less | 9 % less | 744 % more |
| packet_parse_10K | 55 | 44 | 49 | 40 | 485 | 11 % less | 9 % less | 782 % more |

</details>

</details>

<details><summary><b>HashMap, step by step</b>: 0.96× HotSpot+JIT, 1.32× HotSpot-Xint, 0.83× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hashmap-dark.svg"><img alt="HashMap, step by step: the numbers are in the table below" src="images/hashmap.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| put_int_50K | 1.2 (1.1–1.5) | 39.7 (24.3–50.1) | 1.4 (1.3–1.9) | 30.8 (26.4–42.1) | 2.0 (1.6–2.1) | 0.85× | 1.29× | 0.60× |
| get_int_50K | 0.35 (0.31–0.42) | 23.3 (15.2–29.5) | 0.34 (0.28–0.35) | 17.4 (12.7–22.4) | 0.34 (0.31–0.40) | 1.03× | 1.34× | 1.04× |
| put_str_50K | 3.6 (3.0–4.5) | 186 (124–248) | 3.8 (3.0–4.5) | 156 (138–172) | 4.3 (3.6–4.7) | 0.95× | 1.19× | 0.83× |
| get_str_50K | 1.9 (1.8–2.4) | 184 (169–203) | 2.2 (1.6–2.4) | 111 (89.2–164) | 2.3 (2.1–2.4) | 0.88× | 1.66× | 0.84× |
| alloc_50K | 0.17 (0.17–0.22) | 2.2 (1.5–2.6) | 0.17 (0.12–0.18) | 2.2 (2.1–2.6) | 0.23 (0.20–0.27) | 1.03× | 0.99× | 0.77× |
| iface_1M | 0 (0–<0.001) | 223 (176–300) | <0.001 | 140 (135–335) | <0.001 (0–<0.001) | 1.00× | 1.59× | 1.00× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hashmap-memory-dark.svg"><img alt="HashMap, step by step: peak memory: the numbers are in the table below" src="images/hashmap-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| put_int_50K | 761 | 63 | 396 | 58 | 794 | 48 % less | 8 % less | 4 % more |
| get_int_50K | 455 | 52 | 222 | 50 | 532 | 51 % less | 4 % less | 17 % more |
| put_str_50K | 468 | 50 | 208 | 44 | 651 | 56 % less | 12 % less | 39 % more |
| get_str_50K | 354 | 52 | 193 | 46 | 540 | 45 % less | 12 % less | 53 % more |
| alloc_50K | 686 | 90 | 215 | 74 | 748 | 69 % less | 18 % less | 9 % more |
| iface_1M | 68 | 58 | 55 | 54 | 472 | 19 % less | 7 % less | 594 % more |

</details>

</details>

<details><summary><b>Game-tick patterns</b>: 1.18× HotSpot+JIT, 1.17× HotSpot-Xint, 1.70× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/entity-dark.svg"><img alt="Game-tick patterns: the numbers are in the table below" src="images/entity.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| virtual_mega | 98.0 (68.6–126) | 1,675 (1,295–2,415) | 79.5 (61.8–126) | 1,475 (1,224–1,629) | 39.3 (35.9–87.9) | 1.23× | 1.14× | 2.49× |
| kind_switch | 59.8 (43.3–75.6) | 1,904 (1,736–2,066) | 43.5 (32.4–66.4) | 1,340 (1,217–1,584) | 19.5 (18.0–56.7) | 1.38× | 1.42× | 3.06× |
| iterator_scan | 12.4 (7.8–15.5) | 1,581 (1,243–2,448) | 10.6 (7.8–15.3) | 1,471 (1,352–1,576) | 12.3 (10.7–19.7) | 1.16× | 1.07× | 1.00× |
| foreach_lambda | 10.0 (8.1–13.1) | 1,069 (749–1,206) | 10.2 (8.4–15.3) | 978 (913–1,277) | 9.2 (8.8–14.9) | 0.99× | 1.09× | 1.09× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/entity-memory-dark.svg"><img alt="Game-tick patterns: peak memory: the numbers are in the table below" src="images/entity-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| virtual_mega | 57 | 44 | 49 | 40 | 485 | 14 % less | 9 % less | 751 % more |
| kind_switch | 56 | 44 | 50 | 40 | 465 | 11 % less | 9 % less | 730 % more |
| iterator_scan | 95 | 182 | 78 | 172 | 496 | 18 % less | 5 % less | 422 % more |
| foreach_lambda | 59 | 44 | 51 | 40 | 481 | 14 % less | 9 % less | 715 % more |

</details>

</details>

<details><summary><b>Calls and switches</b>: 1.19× HotSpot+JIT, 1.31× HotSpot-Xint, 0.83× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/calls-dark.svg"><img alt="Calls and switches: the numbers are in the table below" src="images/calls.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ctor_6M | 37.9 (32.9–41.5) | 1,661 (1,118–1,775) | 41.4 (35.2–47.7) | 1,114 (1,039–1,477) | 48.4 (44.6–63.8) | 0.92× | 1.49× | 0.78× |
| lambda_5M | 2.6 (2.4–2.9) | 2,022 (1,555–2,339) | 1.8 (1.7–2.2) | 1,868 (1,744–2,224) | 4.3 (3.7–9.0) | 1.42× | 1.08× | 0.59× |
| concat_1M | 9.5 (8.9–10.0) | 2,645 (2,225–3,470) | 7.4 (6.5–8.6) | 2,228 (1,964–2,325) | 13.1 (9.7–25.8) | 1.28× | 1.19× | 0.72× |
| static_native_10M | 22.5 (20.3–22.8) | 679 (668–1,156) | 19.7 (18.5–25.0) | 706 (671–926) | 24.6 (22.7–51.6) | 1.14× | 0.96× | 0.92× |
| intrinsics_4M | 13.6 (13.1–14.7) | 2,899 (1,921–3,251) | 13.0 (11.9–15.5) | 1,223 (1,093–1,589) | 13.4 (11.5–15.6) | 1.04× | 2.37× | 1.01× |
| switch_30M | 159 (144–201) | 1,067 (1,047–1,683) | 113 (104–165) | 923 (832–951) | 154 (112–196) | 1.40× | 1.16× | 1.03× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/calls-memory-dark.svg"><img alt="Calls and switches: peak memory: the numbers are in the table below" src="images/calls-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ctor_6M | 678 | 226 | 189 | 172 | 613 | 72 % less | 24 % less | 10 % less |
| lambda_5M | 59 | 90 | 52 | 116 | 495 | 12 % less | 29 % more | 739 % more |
| concat_1M | 572 | 90 | 189 | 84 | 623 | 67 % less | 7 % less | 9 % more |
| static_native_10M | 56 | 44 | 49 | 40 | 477 | 12 % less | 9 % less | 752 % more |
| intrinsics_4M | 57 | 44 | 49 | 40 | 480 | 14 % less | 9 % less | 742 % more |
| switch_30M | 55 | 44 | 49 | 40 | 480 | 11 % less | 9 % less | 773 % more |

</details>

</details>

<details><summary><b>Ristretto: interpreter</b>: 1.47× HotSpot+JIT, 1.05× HotSpot-Xint, 1.06× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-dark.svg"><img alt="Ristretto: interpreter: the numbers are in the table below" src="images/ristretto.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| int_arithmetic | 82.2 (69.9–85.2) | 770 (587–895) | 77.9 (74.9–81.7) | 820 (631–1,250) | 81.5 (75.8–89.1) | 1.05× | 0.94× | 1.01× |
| long_arithmetic | 74.7 (73.3–89.1) | 705 (687–986) | 80.1 (74.6–98.4) | 862 (548–991) | 82.1 (78.9–86.6) | 0.93× | 0.82× | 0.91× |
| float_arithmetic | 115 (98.8–122) | 745 (525–841) | 113 (108–124) | 861 (480–908) | 122 (113–145) | 1.02× | 0.87× | 0.94× |
| double_arithmetic | 110 (98.5–124) | 715 (605–792) | 118 (112–121) | 771 (484–1,010) | 116 (110–134) | 0.94× | 0.93× | 0.95× |
| conversions | 112 (79.2–121) | 705 (534–742) | 98.0 (92.6–117) | 709 (524–848) | 106 (93.5–127) | 1.14× | 0.99× | 1.05× |
| branch_predictable | 26.8 (16.0–36.6) | 717 (651–758) | 5.0 (4.4–6.9) | 671 (446–890) | 10.2 (8.6–10.8) | 5.36× | 1.07× | 2.63× |
| branch_random | 19.0 (14.0–21.8) | 646 (513–916) | 5.4 (5.2–6.0) | 562 (448–689) | 11.0 (8.4–11.4) | 3.53× | 1.15× | 1.73× |
| tableswitch | 22.4 (18.9–27.8) | 622 (562–897) | 21.5 (18.7–24.5) | 488 (452–643) | 21.6 (20.1–29.1) | 1.05× | 1.28× | 1.04× |
| lookupswitch | 21.5 (15.9–107) | 676 (456–915) | 19.8 (17.5–23.0) | 576 (433–697) | 27.1 (25.4–30.0) | 1.09× | 1.17× | 0.79× |
| static_call | 37.3 (31.1–57.0) | 567 (537–719) | 30.1 (27.7–32.0) | 767 (406–984) | 34.7 (28.3–101) | 1.24× | 0.74× | 1.08× |
| virtual_call | 38.2 (12.7–59.6) | 578 (522–613) | 16.3 (14.4–19.4) | 893 (586–931) | 19.0 (16.9–20.7) | 2.35× | 0.65× | 2.01× |
| interface_call | 61.8 (10.8–96.7) | 594 (540–638) | 13.8 (13.1–18.6) | 595 (546–967) | 19.3 (17.8–25.8) | 4.46× | 1.00× | 3.20× |
| recursion | 41.4 (40.4–53.3) | 635 (461–813) | 45.5 (38.5–65.1) | 744 (518–1,030) | 61.2 (58.5–65.2) | 0.91× | 0.85× | 0.68× |
| array_sequential | 5.2 (5.0–6.3) | 513 (433–838) | 5.8 (5.4–7.6) | 572 (480–647) | 12.9 (12.7–14.4) | 0.90× | 0.90× | 0.41× |
| array_random | 22.2 (20.3–24.6) | 591 (462–725) | 28.4 (17.4–32.9) | 651 (490–813) | 33.7 (25.8–37.7) | 0.78× | 0.91× | 0.66× |
| object_fields | 23.1 (20.8–23.3) | 620 (502–776) | 25.8 (23.8–28.3) | 617 (514–886) | 27.9 (23.5–30.6) | 0.90× | 1.00× | 0.83× |
| allocate_objects | 58.9 (50.1–89.1) | 891 (705–1,047) | 39.4 (33.3–41.8) | 902 (529–1,035) | 55.1 (48.9–70.5) | 1.49× | 0.99× | 1.07× |
| allocate_arrays | 21.2 (20.0–22.2) | 917 (630–1,051) | 13.8 (12.9–15.1) | 664 (504–747) | 22.6 (20.3–35.1) | 1.53× | 1.38× | 0.94× |
| exception_reused | 0.018 (0.017–0.99) | 758 (554–1,111) | 0.0046 (0.0043–0.0056) | 321 (212–438) | 0.0059 (0.0053–2.2) | 3.99× | 2.36× | 3.08× |
| exception_fresh | 396 (346–488) | 910 (674–1,187) | 332 (289–406) | 398 (334–408) | 781 (749–1,567) | 1.19× | 2.29× | 0.51× |
| monitor | 58.1 (55.3–97.6) | 640 (576–1,040) | 67.7 (60.6–72.6) | 760 (599–821) | 78.7 (55.4–98.8) | 0.86× | 0.84× | 0.74× |
| string_scan | 17.2 (4.1–21.0) | 752 (546–929) | 3.6 (3.0–3.9) | 752 (513–983) | 3.9 (3.5–4.2) | 4.81× | 1.00× | 4.39× |
| string_builder | 28.9 (22.4–31.1) | 880 (704–978) | 21.9 (19.6–24.5) | 660 (474–817) | 31.6 (26.6–36.0) | 1.32× | 1.33× | 0.91× |
| arraycopy | 194 (160–229) | 599 (483–909) | 156 (152–206) | 389 (287–567) | 203 (170–246) | 1.24× | 1.54× | 0.96× |
| array_sort | 17.9 (15.4–19.7) | 607 (541–657) | 15.7 (14.0–16.8) | 796 (737–1,006) | 36.9 (31.1–49.9) | 1.14× | 0.76× | 0.49× |
| hashmap | 15.9 (15.3–18.2) | 614 (516–745) | 12.3 (10.4–13.4) | 602 (476–739) | 16.5 (15.2–73.5) | 1.29× | 1.02× | 0.97× |
| arraylist | 18.0 (12.6–22.6) | 674 (496–933) | 12.8 (10.9–14.5) | 698 (445–927) | 21.6 (19.1–25.2) | 1.41× | 0.97× | 0.83× |
| sieve | 24.0 (23.6–29.2) | 557 (490–633) | 28.7 (26.6–29.7) | 486 (442–671) | 38.1 (30.1–51.6) | 0.84× | 1.15× | 0.63× |
| matrix_multiply | 8.5 (7.5–8.8) | 605 (455–696) | 2.7 (2.6–3.3) | 584 (452–807) | 5.5 (3.6–5.7) | 3.14× | 1.04× | 1.56× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-memory-dark.svg"><img alt="Ristretto: interpreter: peak memory: the numbers are in the table below" src="images/ristretto-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| int_arithmetic | 59 | 44 | 50 | 40 | 477 | 15 % less | 9 % less | 708 % more |
| long_arithmetic | 55 | 44 | 50 | 40 | 487 | 9 % less | 9 % less | 785 % more |
| float_arithmetic | 61 | 44 | 50 | 40 | 486 | 18 % less | 9 % less | 697 % more |
| double_arithmetic | 59 | 43 | 50 | 40 | 486 | 15 % less | 7 % less | 724 % more |
| conversions | 60 | 44 | 50 | 40 | 476 | 17 % less | 9 % less | 693 % more |
| branch_predictable | 63 | 44 | 50 | 40 | 481 | 21 % less | 9 % less | 663 % more |
| branch_random | 55 | 44 | 50 | 40 | 486 | 9 % less | 9 % less | 784 % more |
| tableswitch | 63 | 44 | 50 | 40 | 488 | 21 % less | 9 % less | 675 % more |
| lookupswitch | 56 | 43 | 51 | 40 | 487 | 9 % less | 7 % less | 770 % more |
| static_call | 63 | 44 | 51 | 40 | 483 | 19 % less | 9 % less | 667 % more |
| virtual_call | 55 | 44 | 51 | 40 | 487 | 7 % less | 9 % less | 785 % more |
| interface_call | 55 | 44 | 50 | 40 | 480 | 9 % less | 9 % less | 773 % more |
| recursion | 55 | 44 | 50 | 40 | 478 | 9 % less | 9 % less | 769 % more |
| array_sequential | 59 | 44 | 50 | 40 | 482 | 15 % less | 9 % less | 717 % more |
| array_random | 60 | 44 | 50 | 40 | 487 | 17 % less | 9 % less | 712 % more |
| object_fields | 59 | 44 | 50 | 40 | 484 | 15 % less | 9 % less | 720 % more |
| allocate_objects | 761 | 218 | 189 | 172 | 564 | 75 % less | 21 % less | 26 % less |
| allocate_arrays | 716 | 116 | 191 | 158 | 671 | 73 % less | 36 % more | 6 % less |
| exception_reused | 55 | 44 | 51 | 40 | 487 | 7 % less | 9 % less | 785 % more |
| exception_fresh | 350 | 278 | 186 | 172 | 506 | 47 % less | 38 % less | 45 % more |
| monitor | 56 | 44 | 50 | 40 | 482 | 11 % less | 9 % less | 761 % more |
| string_scan | 55 | 44 | 51 | 40 | 478 | 7 % less | 9 % less | 769 % more |
| string_builder | 720 | 156 | 218 | 172 | 684 | 70 % less | 10 % more | 5 % less |
| arraycopy | 56 | 44 | 51 | 40 | 483 | 9 % less | 9 % less | 762 % more |
| array_sort | 290 | 52 | 187 | 48 | 508 | 36 % less | 8 % less | 75 % more |
| hashmap | 454 | 90 | 191 | 92 | 603 | 58 % less | 2 % more | 33 % more |
| arraylist | 572 | 90 | 193 | 96 | 548 | 66 % less | 7 % more | 4 % less |
| sieve | 294 | 60 | 184 | 58 | 504 | 37 % less | 3 % less | 71 % more |
| matrix_multiply | 61 | 44 | 50 | 40 | 483 | 18 % less | 9 % less | 692 % more |

</details>

</details>

<details><summary><b>Ristretto: GC</b>: 1.05× HotSpot+JIT, 1.17× HotSpot-Xint, 0.84× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-gc-dark.svg"><img alt="Ristretto: GC: the numbers are in the table below" src="images/ristretto-gc.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| allocation | 104 (100–107) | 699 (471–877) | 95.2 (91.6–99.7) | 534 (455–840) | 124 (100–138) | 1.09× | 1.31× | 0.84× |
| roots | 40.2 (37.1–52.1) | 940 (601–1,437) | 31.1 (28.4–37.3) | 769 (692–1,165) | 48.3 (44.1–51.6) | 1.29× | 1.22× | 0.83× |
| mixed | 305 (295–336) | 705 (552–764) | 317 (282–327) | 588 (563–713) | 349 (320–376) | 0.96× | 1.20× | 0.87× |
| reference_array | 481 (431–519) | 596 (531–696) | 470 (434–496) | 554 (515–604) | 514 (478–535) | 1.02× | 1.08× | 0.94× |
| fragmentation | 267 (245–271) | 731 (669–972) | 287 (260–314) | 696 (656–826) | 372 (347–397) | 0.93× | 1.05× | 0.72× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-gc-memory-dark.svg"><img alt="Ristretto: GC: peak memory: the numbers are in the table below" src="images/ristretto-gc-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| allocation | 783 | 336 | 285 | 174 | 534 | 64 % less | 48 % less | 32 % less |
| roots | 707 | 196 | 215 | 172 | 658 | 70 % less | 12 % less | 7 % less |
| mixed | 779 | 441 | 389 | 180 | 677 | 50 % less | 59 % less | 13 % less |
| reference_array | 661 | 639 | 215 | 178 | 755 | 67 % less | 72 % less | 14 % more |
| fragmentation | 1,219 | 876 | 1,107 | 432 | 905 | 9 % less | 51 % less | 26 % less |

</details>

</details>

<details><summary><b>Are We Fast Yet</b>: 1.15× HotSpot+JIT, 0.95× HotSpot-Xint, 0.68× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/awfy-dark.svg"><img alt="Are We Fast Yet: the numbers are in the table below" src="images/awfy.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bounce | 16.1 (13.8–20.2) | 680 (497–1,011) | 17.0 (14.7–27.4) | 729 (487–1,052) | 30.3 (27.5–33.3) | 0.95× | 0.93× | 0.53× |
| List | 18.6 (16.2–18.7) | 804 (569–979) | 18.2 (14.6–23.1) | 808 (620–1,211) | 28.9 (24.9–38.8) | 1.02× | 1.00× | 0.64× |
| Mandelbrot | 46.7 (43.3–60.1) | 419 (315–511) | 43.2 (37.7–57.1) | 345 (246–386) | 45.9 (42.1–47.9) | 1.08× | 1.22× | 1.02× |
| NBody | 19.4 (17.3–27.7) | 1,274 (1,098–1,770) | 19.5 (15.7–20.8) | 1,626 (1,256–1,977) | 21.4 (18.1–25.5) | 1.00× | 0.78× | 0.91× |
| Permute | 35.8 (34.2–41.7) | 634 (495–835) | 28.7 (24.3–31.6) | 638 (547–814) | 58.7 (43.1–76.3) | 1.25× | 0.99× | 0.61× |
| Queens | 32.2 (25.2–36.7) | 755 (541–852) | 22.9 (19.7–30.5) | 672 (519–725) | 45.0 (38.9–46.7) | 1.41× | 1.12× | 0.72× |
| Sieve | 34.2 (31.5–38.6) | 582 (498–699) | 28.8 (24.5–34.2) | 642 (622–861) | 51.2 (43.5–54.4) | 1.19× | 0.91× | 0.67× |
| Storage | 39.3 (33.4–58.0) | 601 (496–702) | 20.0 (16.7–25.6) | 797 (497–1,007) | 33.0 (24.2–36.9) | 1.97× | 0.75× | 1.19× |
| Towers | 19.6 (15.9–23.3) | 637 (543–799) | 21.3 (17.0–26.0) | 841 (576–1,085) | 29.7 (23.2–34.8) | 0.92× | 0.76× | 0.66× |
| CD | 17.6 (15.6–19.9) | 438 (400–453) | 19.1 (15.6–20.7) | 447 (425–512) | 40.4 (34.0–44.9) | 0.92× | 0.98× | 0.44× |
| DeltaBlue | 23.9 (18.8–30.0) | 491 (424–676) | 22.4 (19.4–26.9) | 583 (451–711) | 95.7 (51.8–141) | 1.07× | 0.84× | 0.25× |
| Havlak | 58.9 (49.2–65.7) | 2,198 (1,902–2,436) | 52.0 (46.4–61.0) | 2,021 (1,724–2,415) | 71.5 (67.6–94.7) | 1.13× | 1.09× | 0.82× |
| Json | 23.9 (20.4–28.8) | 692 (638–739) | 15.6 (13.8–22.7) | 629 (587–668) | 30.9 (25.0–32.2) | 1.53× | 1.10× | 0.77× |
| Richards | 18.5 (14.5–20.4) | 715 (517–792) | 17.9 (15.2–25.0) | 717 (465–775) | 22.4 (18.6–28.3) | 1.03× | 1.00× | 0.83× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/awfy-memory-dark.svg"><img alt="Are We Fast Yet: peak memory: the numbers are in the table below" src="images/awfy-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bounce | 286 | 48 | 184 | 44 | 506 | 36 % less | 8 % less | 77 % more |
| List | 85 | 44 | 69 | 40 | 500 | 19 % less | 9 % less | 488 % more |
| Mandelbrot | 56 | 44 | 49 | 40 | 487 | 12 % less | 9 % less | 770 % more |
| NBody | 56 | 43 | 50 | 40 | 489 | 11 % less | 7 % less | 773 % more |
| Permute | 57 | 44 | 51 | 40 | 480 | 11 % less | 9 % less | 742 % more |
| Queens | 103 | 46 | 110 | 42 | 503 | 7 % more | 9 % less | 388 % more |
| Sieve | 231 | 56 | 184 | 52 | 504 | 20 % less | 7 % less | 118 % more |
| Storage | 452 | 100 | 189 | 136 | 621 | 58 % less | 36 % more | 37 % more |
| Towers | 64 | 44 | 53 | 40 | 490 | 17 % less | 9 % less | 666 % more |
| CD | 354 | 84 | 187 | 72 | 542 | 47 % less | 14 % less | 53 % more |
| DeltaBlue | 333 | 60 | 191 | 54 | 538 | 43 % less | 10 % less | 62 % more |
| Havlak | 511 | 179 | 226 | 173 | 564 | 56 % less | 3 % less | 10 % more |
| Json | 370 | 80 | 201 | 70 | 570 | 46 % less | 12 % less | 54 % more |
| Richards | 58 | 44 | 52 | 40 | 487 | 10 % less | 9 % less | 740 % more |

</details>

</details>

<details><summary><b>SciMark 2.0</b>: 1.28× HotSpot+JIT, 1.02× HotSpot-Xint, 0.72× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/scimark-dark.svg"><img alt="SciMark 2.0: the numbers are in the table below" src="images/scimark.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| FFT | 18.2 (16.4–24.6) | 597 (521–707) | 17.6 (16.4–23.4) | 506 (382–571) | 20.0 (19.9–26.1) | 1.03× | 1.18× | 0.91× |
| SOR | 48.7 (44.9–74.2) | 579 (475–655) | 40.4 (38.8–49.6) | 488 (358–541) | 48.0 (46.4–55.4) | 1.21× | 1.19× | 1.02× |
| MonteCarlo | 11.7 (10.6–15.9) | 597 (576–886) | 11.0 (10.7–15.4) | 739 (589–892) | 31.0 (16.7–49.2) | 1.06× | 0.81× | 0.38× |
| SparseMatMult | 29.4 (25.1–41.8) | 619 (553–897) | 21.9 (20.3–29.5) | 588 (432–687) | 64.2 (43.4–85.0) | 1.34× | 1.05× | 0.46× |
| LU | 13.5 (12.0–22.5) | 400 (341–472) | 6.9 (6.7–10.3) | 440 (310–513) | 10.9 (10.3–16.1) | 1.95× | 0.91× | 1.23× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/scimark-memory-dark.svg"><img alt="SciMark 2.0: peak memory: the numbers are in the table below" src="images/scimark-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| FFT | 58 | 43 | 50 | 40 | 480 | 14 % less | 7 % less | 728 % more |
| SOR | 56 | 44 | 51 | 40 | 483 | 9 % less | 9 % less | 762 % more |
| MonteCarlo | 55 | 43 | 50 | 40 | 480 | 9 % less | 7 % less | 773 % more |
| SparseMatMult | 61 | 44 | 54 | 40 | 488 | 11 % less | 9 % less | 700 % more |
| LU | 70 | 44 | 70 | 40 | 489 | the same | 9 % less | 599 % more |

</details>

</details>

<details><summary><b>World generation</b>: 1.09× HotSpot+JIT, 1.06× HotSpot-Xint, 0.64× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/worldgen-dark.svg"><img alt="World generation: the numbers are in the table below" src="images/worldgen.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | HotSpot-Xint, ms | JVMCraft+JIT, ms | JVMCraft(int), ms | JVMCraft(wasm), ms | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| noise_2M | 69.3 (68.7–74.4) | 1,918 (1,831–2,649) | 84.6 (83.0–90.3) | 1,764 (1,548–2,211) | 110 (78.4–136) | 0.82× | 1.09× | 0.63× |
| octave_200K | 106 (101–113) | 1,728 (1,677–1,761) | 87.0 (85.1–88.5) | 1,561 (1,382–1,748) | 167 (153–194) | 1.22× | 1.11× | 0.63× |
| binsearch_5M | 59.7 (54.5–64.5) | 1,028 (1,002–1,094) | 58.1 (55.0–70.5) | 881 (802–998) | 128 (126–151) | 1.03× | 1.17× | 0.47× |
| distance_3M | 88.4 (78.9–94.6) | 264 (253–347) | 92.3 (90.8–93.9) | 398 (351–408) | 122 (120–136) | 0.96× | 0.66× | 0.72× |
| blockpos_10M | 16.4 (14.9–16.8) | 789 (771–842) | 10.5 (10.3–11.0) | 537 (477–613) | 21.4 (19.5–24.2) | 1.57× | 1.47× | 0.77× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/worldgen-memory-dark.svg"><img alt="World generation: peak memory: the numbers are in the table below" src="images/worldgen-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | HotSpot-Xint, MiB | JVMCraft+JIT, MiB | JVMCraft(int), MiB | JVMCraft(wasm), MiB | JVMCraft+JIT against HotSpot+JIT | JVMCraft(int) against HotSpot-Xint | JVMCraft(wasm) against HotSpot+JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| noise_2M | 55 | 43 | 50 | 40 | 480 | 9 % less | 7 % less | 773 % more |
| octave_200K | 55 | 44 | 50 | 40 | 484 | 9 % less | 9 % less | 780 % more |
| binsearch_5M | 56 | 44 | 50 | 40 | 473 | 11 % less | 9 % less | 745 % more |
| distance_3M | 55 | 44 | 49 | 40 | 475 | 11 % less | 9 % less | 764 % more |
| blockpos_10M | 55 | 44 | 49 | 40 | 483 | 11 % less | 9 % less | 778 % more |

</details>

</details>

## What ran

|  |  |
| --- | --- |
| Machine | `Intel(R) Core(TM) Ultra 7 155H, 22 threads, Linux` |
| JDK | `25.0.2+10-69 (HotSpot, and the class library of both)` |
| JVMCraft | `commit 93fe6d9, features default, jit` |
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

- [2026-12-25-93fe6d9](history/2026-12-25-93fe6d9.json): 1.35× JVMCraft+JIT: speed relative to HotSpot+JIT; 1.25× JVMCraft(int): speed relative to HotSpot-Xint
- [2026-12-25-d09d8e2](history/2026-12-25-d09d8e2.json): 1.24× JVMCraft+JIT: speed relative to HotSpot+JIT; 30 % less JVMCraft+JIT: peak memory compared with HotSpot+JIT; 1.14× JVMCraft(int): speed relative to HotSpot-Xint; 5 % less JVMCraft(int): peak memory compared with HotSpot-Xint; 0.86× JVMCraft(wasm): speed relative to HotSpot+JIT; 323 % more JVMCraft(wasm): peak memory compared with HotSpot+JIT
- [2026-12-24-7e6d184](history/2026-12-24-7e6d184.json): 1.24× JVMCraft+JIT: speed relative to HotSpot+JIT; 29 % less JVMCraft+JIT: peak memory compared with HotSpot+JIT

Made by `benchmarks/bench.py`.
