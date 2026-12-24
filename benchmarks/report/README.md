# JVMCraft benchmarks

2026-12-24. Speed relative to another JVM: 1.5× means that JVMCraft is 50 % faster. Means are geometric.

- **1.24×** JVMCraft+JIT: speed relative to HotSpot+JIT: 91 of 98 tests as fast or faster; 1.23× in the first runs, with the warm-up
- **29 % less** JVMCraft+JIT: peak memory compared with HotSpot+JIT: less, or at most 10 % more, in 95 of 98 tests

## Speed by group

<picture><source media="(prefers-color-scheme: dark)" srcset="images/overview-dark.svg"><img alt="Speed by group: the numbers are in the table below" src="images/overview.svg"></picture>

<details><summary>Numbers</summary>

| Group | HotSpot+JIT, ms in total | JVMCraft+JIT, ms in total | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| Micro-benchmarks | 46 | 42 | 1.08× (1.07×–1.09×) |
| Fields, casts, strings | 27 | 23 | 1.37× (0.90×–1.52×) |
| Real-world patterns | 20 | 16 | 1.27× (1.22×–1.33×) |
| HashMap, step by step | 4 | 4 | 1.03× (0.99×–1.07×) |
| Game-tick patterns | 98 | 85 | 1.12× (1.11×–1.15×) |
| Calls and switches | 148 | 130 | 1.08× (1.04×–1.11×) |
| Ristretto: interpreter | 1,082 | 888 | 1.38× (1.24×–1.46×) |
| Ristretto: GC | 627 | 649 | 1.02× (1.00×–1.03×) |
| Are We Fast Yet | 336 | 241 | 1.38× (1.20×–1.52×) |
| SciMark 2.0 | 87 | 75 | 1.20× (1.14×–1.52×) |
| World generation | 291 | 273 | 1.13× (1.10×–1.38×) |

</details>

## Peak memory by group

<picture><source media="(prefers-color-scheme: dark)" srcset="images/memory-by-group-dark.svg"><img alt="Peak memory by group: the numbers are in the table below" src="images/memory-by-group.svg"></picture>

<details><summary>Numbers</summary>

| Group | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| Micro-benchmarks | 58 | 53 | 9 % less |
| Fields, casts, strings | 141 | 96 | 32 % less |
| Real-world patterns | 122 | 101 | 17 % less |
| HashMap, step by step | 506 | 219 | 57 % less |
| Game-tick patterns | 62 | 59 | 5 % less |
| Calls and switches | 124 | 79 | 36 % less |
| Ristretto: interpreter | 103 | 74 | 28 % less |
| Ristretto: GC | 997 | 353 | 65 % less |
| Are We Fast Yet | 164 | 114 | 30 % less |
| SciMark 2.0 | 58 | 57 | 2 % less |
| World generation | 55 | 50 | 9 % less |

</details>

## Tests of each group

<details><summary><b>Micro-benchmarks</b>: 1.08× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/simple-dark.svg"><img alt="Micro-benchmarks: the numbers are in the table below" src="images/simple.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| sum_10M | 2.4 (2.4–2.6) | 2.0 (2.0–2.1) | 1.22× |
| fib_1M | 0.25 (0.24–0.25) | 0.24 (0.23–0.26) | 1.01× |
| array_10Mx1K | 0.74 (0.73–0.79) | 0.72 (0.68–0.75) | 1.03× |
| sort_5K | 21.8 (21.3–23.2) | 18.9 (18.2–19.7) | 1.15× |
| virtual_5M | <0.001 | <0.001 (0–<0.001) | 1.00× |
| arraybox_5M | <0.001 | <0.001 (0–<0.001) | 1.00× |
| str_hash_100K | 17.7 (17.4–18.6) | 18.2 (17.9–18.9) | 0.97× |
| alloc_byte8_10M | 2.7 (2.6–2.8) | 2.1 (2.1–2.2) | 1.28× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/simple-memory-dark.svg"><img alt="Micro-benchmarks: peak memory: the numbers are in the table below" src="images/simple-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| sum_10M | 55 | 50 | 9 % less |
| fib_1M | 55 | 50 | 9 % less |
| array_10Mx1K | 56 | 56 | the same |
| sort_5K | 56 | 52 | 7 % less |
| virtual_5M | 58 | 50 | 14 % less |
| arraybox_5M | 58 | 50 | 14 % less |
| str_hash_100K | 55 | 50 | 9 % less |
| alloc_byte8_10M | 71 | 64 | 10 % less |

</details>

</details>

<details><summary><b>Fields, casts, strings</b>: 1.37× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hot-paths-dark.svg"><img alt="Fields, casts, strings: the numbers are in the table below" src="images/hot-paths.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| field_20M | 4.7 | 4.7 (4.6–4.7) | 1.00× |
| cast_20M | 8.7 (8.6–9.4) | 9.3 (9.2–9.9) | 0.93× |
| concat_only | 1.8 (1.4–2.3) | 1.0 (0.94–1.3) | 1.82× |
| put_prebuilt | 9.0 (8.9–9.0) | 6.8 (6.7–11.0) | 1.32× |
| get_prebuilt | 2.4 (2.1–2.5) | 1.4 (1.4–2.5) | 1.68× |
| hashCode_only | 0.47 (0.43–0.49) | 0.27 (0.18–0.78) | 1.74× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hot-paths-memory-dark.svg"><img alt="Fields, casts, strings: peak memory: the numbers are in the table below" src="images/hot-paths-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| field_20M | 55 | 49 | 11 % less |
| cast_20M | 55 | 50 | 9 % less |
| concat_only | 452 | 191 | 58 % less |
| put_prebuilt | 1,030 | 385 | 63 % less |
| get_prebuilt | 83 | 73 | 12 % less |
| hashCode_only | 67 | 61 | 9 % less |

</details>

</details>

<details><summary><b>Real-world patterns</b>: 1.27× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/real-dark.svg"><img alt="Real-world patterns: the numbers are in the table below" src="images/real.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| hashmap_50K | 2.8 (2.8–3.0) | 2.9 (2.6–3.1) | 0.96× |
| arraylist_1M | 0.75 (0.72–0.81) | 0.78 (0.76–0.83) | 0.95× |
| string_build_50K | 0.36 (0.36–0.37) | 0.35 (0.34–0.37) | 1.04× |
| string_split_50K | 4.8 (4.8–5.0) | 2.3 (2.2–2.3) | 2.15× |
| entity_traverse | 4.3 (4.3–4.5) | 3.7 (3.6–3.9) | 1.16× |
| chunk_fill_500 | 0.14 (0.13–0.14) | 0.10 (0.100–0.10) | 1.38× |
| light_propagate | 0.36 (0.36–0.41) | 0.32 (0.31–0.33) | 1.12× |
| collision_500 | 1.2 (1.2–1.4) | 0.32 (0.30–0.32) | 3.90× |
| registry_100K | 0.25 (0.22–0.27) | 0.29 (0.26–0.31) | 0.84× |
| packet_parse_10K | 4.9 (4.7–5.2) | 5.3 (5.3–5.4) | 0.92× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/real-memory-dark.svg"><img alt="Real-world patterns: peak memory: the numbers are in the table below" src="images/real-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| hashmap_50K | 460 | 203 | 56 % less |
| arraylist_1M | 451 | 197 | 56 % less |
| string_build_50K | 453 | 193 | 57 % less |
| string_split_50K | 55 | 50 | 9 % less |
| entity_traverse | 97 | 91 | 6 % less |
| chunk_fill_500 | 104 | 184 | 77 % more |
| light_propagate | 65 | 61 | 6 % less |
| collision_500 | 68 | 100 | 47 % more |
| registry_100K | 60 | 54 | 10 % less |
| packet_parse_10K | 55 | 52 | 5 % less |

</details>

</details>

<details><summary><b>HashMap, step by step</b>: 1.03× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hashmap-dark.svg"><img alt="HashMap, step by step: the numbers are in the table below" src="images/hashmap.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| put_int_50K | 0.62 (0.61–0.62) | 0.78 (0.74–0.79) | 0.79× |
| get_int_50K | 0.15 (0.13–0.17) | 0.13 (0.12–0.13) | 1.18× |
| put_str_50K | 2.0 (1.9–2.1) | 1.9 (1.8–2.1) | 1.04× |
| get_str_50K | 0.95 (0.86–1.1) | 0.86 (0.75–1.0) | 1.10× |
| alloc_50K | 0.095 (0.089–0.10) | 0.085 (0.081–0.087) | 1.11× |
| iface_1M | 0 | 0 | 1.00× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/hashmap-memory-dark.svg"><img alt="HashMap, step by step: peak memory: the numbers are in the table below" src="images/hashmap-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| put_int_50K | 1,138 | 469 | 59 % less |
| get_int_50K | 848 | 395 | 53 % less |
| put_str_50K | 543 | 268 | 51 % less |
| get_str_50K | 485 | 205 | 58 % less |
| alloc_50K | 942 | 192 | 80 % less |
| iface_1M | 70 | 57 | 19 % less |

</details>

</details>

<details><summary><b>Game-tick patterns</b>: 1.12× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/entity-dark.svg"><img alt="Game-tick patterns: the numbers are in the table below" src="images/entity.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| virtual_mega | 52.6 (51.2–53.8) | 47.1 (46.9–48.9) | 1.12× |
| kind_switch | 32.3 (31.4–32.7) | 25.5 (23.8–27.7) | 1.27× |
| iterator_scan | 6.5 (6.4–7.0) | 6.1 (5.8–6.3) | 1.07× |
| foreach_lambda | 6.7 (6.6–6.9) | 6.4 (6.2–6.4) | 1.05× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/entity-memory-dark.svg"><img alt="Game-tick patterns: peak memory: the numbers are in the table below" src="images/entity-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| virtual_mega | 50 | 52 | 4 % more |
| kind_switch | 56 | 52 | 7 % less |
| iterator_scan | 89 | 82 | 8 % less |
| foreach_lambda | 60 | 56 | 7 % less |

</details>

</details>

<details><summary><b>Calls and switches</b>: 1.08× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/calls-dark.svg"><img alt="Calls and switches: the numbers are in the table below" src="images/calls.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| ctor_6M | 21.0 (19.7–22.9) | 23.4 (23.1–23.8) | 0.90× |
| lambda_5M | 1.6 | 1.2 | 1.36× |
| concat_1M | 4.9 (4.7–5.1) | 4.5 (4.5–4.9) | 1.07× |
| static_native_10M | 13.2 (12.9–13.6) | 13.9 (13.4–14.3) | 0.95× |
| intrinsics_4M | 8.6 (8.3–8.9) | 8.5 (8.4–8.8) | 1.01× |
| switch_30M | 98.6 (86.7–111) | 78.2 (74.6–85.5) | 1.26× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/calls-memory-dark.svg"><img alt="Calls and switches: peak memory: the numbers are in the table below" src="images/calls-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| ctor_6M | 733 | 192 | 74 % less |
| lambda_5M | 60 | 54 | 10 % less |
| concat_1M | 481 | 191 | 60 % less |
| static_native_10M | 56 | 50 | 11 % less |
| intrinsics_4M | 56 | 50 | 11 % less |
| switch_30M | 56 | 50 | 11 % less |

</details>

</details>

<details><summary><b>Ristretto: interpreter</b>: 1.38× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-dark.svg"><img alt="Ristretto: interpreter: the numbers are in the table below" src="images/ristretto.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| int_arithmetic | 53.8 (52.8–56.9) | 55.0 (54.4–55.7) | 0.98× |
| long_arithmetic | 57.2 (56.4–58.1) | 53.8 (52.5–55.1) | 1.06× |
| float_arithmetic | 80.9 (78.0–81.6) | 84.8 (80.9–88.9) | 0.95× |
| double_arithmetic | 81.1 (76.9–85.5) | 81.9 (79.6–84.5) | 0.99× |
| conversions | 69.6 (67.3–70.0) | 67.9 (66.2–69.2) | 1.03× |
| branch_predictable | 15.8 (12.1–16.2) | 2.8 (2.8–3.0) | 5.57× |
| branch_random | 11.3 (10.2–12.2) | 3.4 (3.3–3.8) | 3.29× |
| tableswitch | 15.4 (14.5–17.1) | 12.9 (12.3–14.4) | 1.19× |
| lookupswitch | 13.4 (12.4–15.6) | 12.5 (12.2–12.6) | 1.07× |
| static_call | 27.1 (21.2–30.2) | 22.1 (20.3–22.9) | 1.23× |
| virtual_call | 29.0 (8.2–31.6) | 9.4 (8.9–10.6) | 3.07× |
| interface_call | 22.6 (7.4–39.6) | 9.4 (9.0–9.6) | 2.40× |
| recursion | 26.7 (26.1–26.9) | 25.7 (25.0–27.8) | 1.04× |
| array_sequential | 4.0 (3.7–4.3) | 3.5 (3.5–3.7) | 1.13× |
| array_random | 12.8 (11.4–13.2) | 14.4 (13.9–15.2) | 0.89× |
| object_fields | 16.6 (15.8–18.6) | 16.0 (15.7–16.4) | 1.04× |
| allocate_objects | 47.0 (31.5–57.3) | 23.7 (23.0–24.6) | 1.98× |
| allocate_arrays | 12.8 (11.6–13.6) | 7.7 (7.4–8.0) | 1.67× |
| exception_reused | 0.012 (0.012–0.015) | 0.043 (0.040–0.044) | 0.28× |
| exception_fresh | 246 (229–319) | 171 (168–177) | 1.44× |
| monitor | 41.3 (40.3–41.7) | 40.3 (39.6–42.7) | 1.02× |
| string_scan | 11.4 (2.5–12.0) | 2.4 (2.4–2.6) | 4.67× |
| string_builder | 14.0 (13.5–14.6) | 12.4 (12.1–13.3) | 1.13× |
| arraycopy | 118 (111–183) | 111 (110–120) | 1.06× |
| array_sort | 9.9 (9.7–10.8) | 10.4 (10.1–11.6) | 0.95× |
| hashmap | 10.3 (10.0–10.6) | 7.4 (7.1–7.9) | 1.39× |
| arraylist | 10.2 (9.3–11.3) | 7.0 (6.9–7.3) | 1.47× |
| sieve | 18.4 (17.5–19.2) | 17.1 (16.6–18.2) | 1.08× |
| matrix_multiply | 5.5 (5.1–5.6) | 1.7 (1.6–1.8) | 3.29× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-memory-dark.svg"><img alt="Ristretto: interpreter: peak memory: the numbers are in the table below" src="images/ristretto-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| int_arithmetic | 57 | 51 | 11 % less |
| long_arithmetic | 51 | 51 | the same |
| float_arithmetic | 56 | 51 | 9 % less |
| double_arithmetic | 61 | 51 | 16 % less |
| conversions | 57 | 51 | 11 % less |
| branch_predictable | 55 | 51 | 7 % less |
| branch_random | 55 | 50 | 9 % less |
| tableswitch | 55 | 51 | 7 % less |
| lookupswitch | 56 | 51 | 9 % less |
| static_call | 56 | 50 | 11 % less |
| virtual_call | 59 | 51 | 14 % less |
| interface_call | 55 | 51 | 7 % less |
| recursion | 55 | 50 | 9 % less |
| array_sequential | 55 | 51 | 7 % less |
| array_random | 55 | 51 | 7 % less |
| object_fields | 55 | 51 | 7 % less |
| allocate_objects | 573 | 191 | 67 % less |
| allocate_arrays | 718 | 219 | 69 % less |
| exception_reused | 55 | 51 | 7 % less |
| exception_fresh | 352 | 189 | 46 % less |
| monitor | 55 | 50 | 9 % less |
| string_scan | 55 | 51 | 7 % less |
| string_builder | 740 | 193 | 74 % less |
| arraycopy | 56 | 50 | 11 % less |
| array_sort | 352 | 190 | 46 % less |
| hashmap | 583 | 195 | 67 % less |
| arraylist | 718 | 193 | 73 % less |
| sieve | 355 | 187 | 47 % less |
| matrix_multiply | 56 | 51 | 9 % less |

</details>

</details>

<details><summary><b>Ristretto: GC</b>: 1.02× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-gc-dark.svg"><img alt="Ristretto: GC: the numbers are in the table below" src="images/ristretto-gc.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| allocation | 54.9 (54.3–55.2) | 54.3 (54.0–55.1) | 1.01× |
| roots | 21.1 (20.4–21.3) | 16.0 (15.4–17.6) | 1.32× |
| mixed | 173 (169–176) | 169 (166–172) | 1.03× |
| reference_array | 247 (245–252) | 253 (250–261) | 0.97× |
| fragmentation | 131 (131–132) | 157 (156–157) | 0.84× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ristretto-gc-memory-dark.svg"><img alt="Ristretto: GC: peak memory: the numbers are in the table below" src="images/ristretto-gc-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| allocation | 801 | 190 | 76 % less |
| roots | 958 | 288 | 70 % less |
| mixed | 907 | 254 | 72 % less |
| reference_array | 825 | 250 | 70 % less |
| fragmentation | 1,716 | 1,588 | 7 % less |

</details>

</details>

<details><summary><b>Are We Fast Yet</b>: 1.38× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/awfy-dark.svg"><img alt="Are We Fast Yet: the numbers are in the table below" src="images/awfy.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| Bounce | 14.2 (11.5–17.1) | 12.1 (11.1–12.3) | 1.17× |
| List | 13.0 (12.4–13.8) | 12.6 (11.8–13.6) | 1.03× |
| Mandelbrot | 38.7 (33.1–45.2) | 32.0 (30.8–32.4) | 1.21× |
| NBody | 16.6 (14.6–18.6) | 13.5 (13.0–14.3) | 1.23× |
| Permute | 33.3 (28.5–42.5) | 22.3 (21.1–23.7) | 1.49× |
| Queens | 26.2 (23.5–32.2) | 17.8 (17.1–18.8) | 1.47× |
| Sieve | 28.0 (24.0–31.1) | 20.9 (19.2–21.0) | 1.34× |
| Storage | 35.7 (30.7–38.5) | 14.2 (13.1–15.3) | 2.52× |
| Towers | 22.9 (18.4–27.0) | 14.4 (13.5–15.1) | 1.59× |
| CD | 15.1 (12.4–17.4) | 13.6 (11.4–14.0) | 1.11× |
| DeltaBlue | 13.9 (12.9–15.8) | 10.9 (8.8–12.9) | 1.27× |
| Havlak | 42.3 (34.7–49.6) | 32.5 (30.4–37.3) | 1.30× |
| Json | 18.1 (16.3–25.9) | 11.2 (9.7–11.5) | 1.61× |
| Richards | 17.7 (13.4–22.3) | 12.7 (11.7–15.3) | 1.39× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/awfy-memory-dark.svg"><img alt="Are We Fast Yet: peak memory: the numbers are in the table below" src="images/awfy-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| Bounce | 307 | 186 | 39 % less |
| List | 102 | 86 | 16 % less |
| Mandelbrot | 55 | 52 | 5 % less |
| NBody | 56 | 52 | 7 % less |
| Permute | 58 | 54 | 7 % less |
| Queens | 105 | 147 | 40 % more |
| Sieve | 349 | 186 | 47 % less |
| Storage | 451 | 192 | 57 % less |
| Towers | 66 | 58 | 12 % less |
| CD | 354 | 190 | 46 % less |
| DeltaBlue | 364 | 199 | 45 % less |
| Havlak | 595 | 200 | 66 % less |
| Json | 377 | 205 | 46 % less |
| Richards | 58 | 55 | 5 % less |

</details>

</details>

<details><summary><b>SciMark 2.0</b>: 1.20× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/scimark-dark.svg"><img alt="SciMark 2.0: the numbers are in the table below" src="images/scimark.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| FFT | 13.4 (12.5–18.1) | 13.4 (12.0–13.8) | 1.00× |
| SOR | 33.9 (29.0–47.9) | 31.9 (28.7–32.7) | 1.06× |
| MonteCarlo | 8.4 (7.7–11.6) | 8.4 (7.6–8.8) | 1.01× |
| SparseMatMult | 21.3 (20.2–24.7) | 15.0 (12.7–16.9) | 1.42× |
| LU | 10.4 (9.4–15.0) | 6.3 (5.6–6.7) | 1.64× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/scimark-memory-dark.svg"><img alt="SciMark 2.0: peak memory: the numbers are in the table below" src="images/scimark-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| FFT | 58 | 54 | 7 % less |
| SOR | 52 | 54 | 4 % more |
| MonteCarlo | 56 | 50 | 11 % less |
| SparseMatMult | 55 | 56 | 2 % more |
| LU | 70 | 74 | 6 % more |

</details>

</details>

<details><summary><b>World generation</b>: 1.13× HotSpot+JIT</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/worldgen-dark.svg"><img alt="World generation: the numbers are in the table below" src="images/worldgen.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, ms | JVMCraft+JIT, ms | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| noise_2M | 58.7 (57.9–68.6) | 70.7 (68.8–72.2) | 0.83× |
| octave_200K | 91.2 (88.4–99.8) | 70.4 (68.4–71.3) | 1.29× |
| binsearch_5M | 49.0 (48.4–88.0) | 47.3 (46.8–48.8) | 1.04× |
| distance_3M | 77.9 (76.0–82.1) | 76.1 (74.3–78.0) | 1.02× |
| blockpos_10M | 14.2 (13.9–14.9) | 8.8 (8.7–9.0) | 1.62× |

</details>

<picture><source media="(prefers-color-scheme: dark)" srcset="images/worldgen-memory-dark.svg"><img alt="World generation: peak memory: the numbers are in the table below" src="images/worldgen-memory.svg"></picture>

<details><summary>Numbers</summary>

| Test | HotSpot+JIT, MiB | JVMCraft+JIT, MiB | JVMCraft+JIT against HotSpot+JIT |
| --- | ---: | ---: | ---: |
| noise_2M | 55 | 50 | 9 % less |
| octave_200K | 56 | 50 | 11 % less |
| binsearch_5M | 55 | 49 | 11 % less |
| distance_3M | 55 | 50 | 9 % less |
| blockpos_10M | 55 | 50 | 9 % less |

</details>

</details>

## What ran

|  |  |
| --- | --- |
| Machine | `Intel(R) Core(TM) Ultra 7 155H, 22 threads, Linux` |
| JDK | `25.0.2+10-69 (HotSpot, and the class library of both)` |
| JVMCraft | `commit 7e6d184, features copygc, default, gc, jit, threaded, tlab` |
| CPUs | `12 of them: 0,1,2,3,4,5,6,7,8,9,10,11` |
| HotSpot+JIT | `java` |
| JVMCraft+JIT | `jvmcraft` |
| Times | `each at least 100 ms per test; with compilers the second half of the runs in 3 s, with interpreters a single run` |
| Rounds | `4, and their median; each with the tests in another order, and the JVMs take turns in being the first` |
| Peak memory | `of a process for each test, after a second` |

Made by `benchmarks/bench.py`.
