# 工程技能工作流与原装上游技能来源

本目录中文技能已针对 quickAgent 改写，保留项目证据、只读权限和总工确认流程；第三方原装上游技能按原样只读保存在 `vendor_skills/` 下（保留许可证，不篡改原文），运行期标准有效性与强条真伪统一由 `rag-go` 实时接口核验。

## 一、自研/改写工作流参考来源
- 编制与审查分离、素材分级、专家意见逐项回查参考 [ArchSightLabs/archsight-aios](https://github.com/ArchSightLabs/archsight-aios/tree/7db70120401d2baeb7d643db4c3e5533e9345de5/skills) 的 `aios-scheme-write` 和 `aios-scheme-audit`。见 [Apache-2.0](./licenses/archsight-aios.txt)。
- 业主意见定位、修改确认和依据新稿回复参考 [PengYuyan888/construction-scheme-modify](https://github.com/PengYuyan888/construction-scheme-modify/tree/c37754074ad89950acb7415ac91e7479adf3fe8c)。见 [MIT](./licenses/construction-scheme-modify.txt)。
- 图纸变更复核的原始署名及许可见 [设计变更复核](./design-change-review/SKILL.md)。

## 二、方案编制融合定型包（`vendor_skills/` 原装保留）
- **水电工程主干**：`water-engineering-skill/`（MIT，`WhOleit-hub/water-engineering-skill`）
- **地下岩土与爆破主干**：`domain-experts/roles/{mining-geological-engineer,blaster}/`（MIT，`wonsukchoi/domain-experts`）
- **证据链净化写作**：`archsight-aios/skills/aios-scheme-write/`（Apache-2.0，`ArchSightLabs/archsight-aios`）
- **工序分解 / ITP / JSHA / 图纸换版 / 受力推理**：`construction-agent-skills/skills/`（CC BY 4.0，`constructelligence-lab/construction-agent-skills`）
- **岩土受力校核外挂**：`fsr-geotech/`（SkillHub `fsr-geotech`，含 `LICENSE.md`）
- **48号文计算书审核外挂**：`calculation-audit/`（SkillHub `calculation-audit`）
- **临电全负荷与防反送电外挂**：`pengge-temporary-power-safety/`（SkillHub `pengge-liaogongcheng-construction-site-temporary-power-safety-control-assistant`）
- **危大方案论证防退件外挂**：`pengge-high-risk-demonstration/`（SkillHub `pengge-liaogongcheng-high-risk-construction-plan-demonstration-assistant`）

## 三、十四局纯原理编制底座与纯工具集（`plan_authoring_14ju/`）
- 基于 `universal-construction-plan-mcp` 迁入并完成十四局定型净化：彻底删除硬编码静态假强条表（强条 100% 经 `rag-go` 实时检索核验并与第 2.2 节双向零孤儿闭合）、固化第 2 章四节家法与电建/十四局企标分层、修复 LEC 10 列无序号偏移 bug、物理隔离竖井/斜井/衬砌台车/水处理池体跨专业串味、新增高海拔风压修正/多工作面资源咬合/临电含风机与防反送电闭锁/48号文计算书与起重表独立体检、升级双版 `.docx`（干净报审版 + 右侧气泡溯源审稿版）一键交付。
