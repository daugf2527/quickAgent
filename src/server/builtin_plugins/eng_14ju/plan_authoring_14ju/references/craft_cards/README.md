# 标准工艺卡库（RAG 现行有效规范实证驱动）

本目录用于存放**零项目名称、零供应商套话、100% 溯源至现行有效国家/行业规范原文**的可复用工艺卡（供 `run_ch4_v13_proto.py` 与 `plan_v13_ch5_10.py` 按关键词自动挂载）。

## 硬约束（禁止离线手编数值）
1. 所有量化参数与条文摘录必须由 `scripts/build_craft_cards.py` 连接线上 `rag-go`（`POST /api/v1/retriever` + `POST /api/v1/standards/check-batch`）实证抽取，并保留 `{standard_code, standard_name, page_start, sector_label, binding_force_label, snippet, verified_as_of}`。
2. 凡废止/替代、未通过 `active` 核验或含旧供应商套话的片段，一律丢弃不入库。
3. 本机连回 `rag-go`（`10.83.252.3:8082`）后执行生成：
   ```bash
   python3 scripts/build_craft_cards.py --rag-url http://127.0.0.1:8082 --as-of-date <YYYY-MM-DD>
   ```
4. `index.json` 未生成前，流水线自动退化为仅依赖每节实时 `rag-go` 检索原文，不会报错或注入虚构数值。
