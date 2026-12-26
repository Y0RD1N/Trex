"""Los cuerpos de los dinosaurios, pixel a pixel, y sus paletas."""

WOOD, WOOD_D, WOOD_L = "#94673c", "#654425", "#bd8f58"
INK = "#1d1a15"
WHITE = "#fbf5e4"
BASE = {"W": WHITE, "E": INK, "K": INK}
CLAUDE = {**BASE, "B": "#d27652", "D": "#a35038", "L": "#efbd98", "F": "#b75a3e", "R": "#f0c9a4", "C": WHITE, "N": "#fbf0d6"}
CODEX = {**BASE, "B": "#4d93dc", "D": "#3166a6", "L": "#c0dbf2", "S": "#25507f", "C": WHITE}
AGY = {**BASE, "B": "#2ba67b", "D": "#1b7657", "L": "#c8ebd2", "S": "#e7b94e", "Y": "#f0cf7a", "M": "#7fd0aa", "m": "#4fae87"}
TREX = {**BASE, "B": "#e6dcc1", "D": "#b8aa88", "L": "#fbf6e6", "A": "#4fb8a3", "a": "#358573", "C": INK, "P": "#cbbd9b"}
EDGE = {"claude": "#45201a", "codex": "#13263f", "agy": "#0c3227", "trex": "#463d2c"}

# ------------------------------------------------------------------ cuerpos

TREX_BODY = [
    "................BBBBBBBB......",
    "...............BBBBBBBBBBB....",
    "..............BBPBBBBBBBBBB...",
    "..............BPBWEBBBBBBBBB..",
    "..............BBBEEBBBBBBBKB..",
    "..............BBBBBBBBBBBBBB..",
    "..............BPBBBBBBBBBBBB..",
    "..............BBBBBKKKKKKKK...",
    "..............DBBBBWLWLWL.....",
    "..............DBBBBLLLLL......",
    ".............aAAAAAAL.........",
    "............aaAAAAAA..........",
    "D..........BBaAAALLL..........",
    "DB........BPBBBAALLLB.........",
    ".DBB.....BBPBBBBBLLLBBB.......",
    ".DBBPB.BPBBBBBBBBLLL.B........",
    "..DBBBBBBPBBBBBBBLLL..........",
    "...DDBBBBBBBBBBBBLL...........",
    ".....DDDBBBBBBBBBL............",
    "........DDBBBBBBB.............",
]
TREX_LEGS = [[
    ".........DDDDBBBB.............",
    ".........DDD.BBBB.............",
    ".........DD...BBB.............",
    ".........DDD..BBBB............",
], [
    ".........DDDDBBBB.............",
    "........DDD..BBBB.............",
    "........DD....BBB.............",
    "........DDD...BBBB............",
]]
TREX_SLEEP = [
    "..............BBBBB..............",
    "..........BBBBBPBBBBB............",
    ".........BBPBBBBBPBBBB..BBBBBB...",
    ".......BBBBBPBBBBBBBBaABBBBBBBBB.",
    "......BBBBBBBBBBBBBBBaABBBBBBBBBB",
    ".....BBBBBBBBBBBBBBBBaABBKKBBBBBB",
    "....DBBBBBBBBBBBBBBBBaABBBBBBBBBB",
    "..DDDBBBBBBDDDBBBBBLLaABBBKKKKKKK",
    "DDDBDDBBBBDDDDDBBBLLLLaBLLLLLLLL.",
    "DDDDDDDDDDDDDDDDDBBBLLLLLLLLLLL..",
]
TRIKE_BODY = [
    "..................RFFR............",
    "................RFFFFFFR..........",
    "...............RFFDFFDFFR.....N...",
    "...............FFFFFFFFFF...NN....",
    "..............RFDFFBBBBBB.NNN.....",
    "..............FFFFBBBBBBBNNN......",
    ".........BBBB.FFFBBBBWEBBBB...N...",
    "......BBBBBBBBRFFBBBBEEBBBBB.NN...",
    "....BBBBBBBBBBFFFBBBBBBBBBBBNNN...",
    "...BBBBDBBBBBBRFFBBBBBBBBBBBBB....",
    "..BBBBBBBBDBBBBFFFBBBBBBBBBBBBN...",
    ".BBBBBBBBBBBBBBRFFFBBBBBBKKKKN....",
    "DBBBBDBBBBBBBBBBRFFFBBBBLLLLL.....",
    "DBBBBBBBBDBBBBBBBBRFFBBLL.........",
    "D.BBBBBBBBBBBBBBBBBBBB............",
    "D.DBBBBBBBBBBBBBBBBBB.............",
    "...DDLLLLLLLLLLLLBBB..............",
]
TRIKE_LEGS = [[
    "...DDDD.BBB..DDDBBBB..............",
    "...DDD..BBB..DDD.BBB..............",
    "...DDD..BBB..DDD.BBB..............",
    "...DDD..BBBB.DDD.BBBB.............",
], [
    "...DDDDBBB...DDDBBBB..............",
    "....DDDBBB..DDD..BBB..............",
    "....DDDBBB..DDD..BBB..............",
    "....DDDBBBB.DDD..BBBB.............",
]]
RAPTOR_BODY = [
    "...................SBBBBBB......",
    "..................SSBBBBBBBBB...",
    "..................SBBWEBBBBBBB..",
    "...................SBEEBBBBBBB..",
    "...................BBBBBBKKKK...",
    "..................SBBBBKWLWL....",
    "..................SBBBBLLL......",
    ".................SBBBB..........",
    "................SBBBBL..........",
    "S..............SBBBBLL..........",
    "BB...........SSBBBBBLL..........",
    ".BSB.......SSBBSBBBBLL..........",
    "..BBBBS.SSSBBSBBSBBBL...........",
    "...BBSBBBBSBBBSBBBBLL...........",
    ".....BBBBBBBBBBBBBBLL...........",
    "........BBBBBBBBBBLL............",
    "..........DDBBBBBBL.............",
]
RAPTOR_LEGS = [[
    "..........DDDBBBB...............",
    ".........DDD..BBB...............",
    ".........DD....BBB..............",
    ".........DD.....BB..............",
    "..........DD...BB...............",
    ".........DDDC..BBBC.............",
], [
    "..........DDDBBBB...............",
    ".........DDD..BBB...............",
    "........DD....BBB...............",
    ".........DD....BB...............",
    ".........DD...BB................",
    "........DDDC..BBBC..............",
]]
RAPTOR_SLEEP = [
    "............SSSS................",
    ".........SSBBBSBBS..............",
    ".......SBBSBBBBSBBB.............",
    "......SBBBBSBBBBBBBB..BBBBB.....",
    ".....SBBBBBBBBBBBBBBSBBBBBBBB...",
    ".....BBBBBBBBBBBBBBBSBBKKBBBBB..",
    "....DBBBBBBBDDBBBBBBBBBBBBBBBB..",
    "DD..DBBBBBBDDDDBBBBLLBBBKKKKK...",
    ".DDDDDBBBBBDDDDDBBLLLLLLLLL.....",
    "..DDDDDDDDDDDDDDDDDDDDD.........",
]
PTERO_HEAD = [
    "SSS.....................",
    ".SSSSS..................",
    "...SSSSBBBB.............",
    ".....SBBBWEB............",
    "......BBBEEBBYYYYYY.....",
    "......BBBBBBBYYYYYYYYY..",
    "......BBBBBKKKKKYYY.....",
    ".....BBBB.LLYYY.........",
    "....BBBBL...............",
]
PTERO_BODY = [
    ".......BBBBBL...........",
    "....BBBBBBBLL...........",
    "..BBBBBBBLLL............",
    ".DBBBBBLLL..............",
    "DD.DBB..................",
    "D..DD...................",
]
PTERO_SLEEP = [
    "....Y...Y....",
    "....YB.BY....",
    "...mBBBBBm...",
    "..mMBBBBBMm..",
    "..mMMBBBMMm..",
    ".mMMMBBBMMMm.",
    ".mMMmMBMmMMm.",
    ".mMMmMMMmMMm.",
    ".mMMmMMMmMMm.",
    ".mMMMmMmMMMm.",
    "..mMMmMmMMm..",
    "..mMMMmMMMm..",
    "...mMMmMMm...",
    "...mBBBBBm...",
    "....BKBKB....",
    "....BBBBB....",
    ".....YYY.S...",
    ".....YY.SS...",
    "......Y.S....",
]
BONE = ["NN....NN", "NNNNNNNN", ".NNNNNN.", "NNNNNNNN", "NN....NN"]
QUESTION = [".####.", "##..##", "...##.", "..##..", "......", "..##..", "..##.."]
ZED = ["###", ".#.", "###"]

TRIKE_SEAT = [
    "........BBBBBBBBBBBB......",
    ".......BBBBBBBBBBBBLL.....",
    "......BBBDBBBBBBBBLLL.....",
    ".....BBBBBBBBBBBBBLLLL....",
    "....BBBBBBDBBBBBBBLLLL....",
    "...BBBBBBBBBBBBBBBLLLL....",
    "D..BBBBDBBBBBBBBBBLLLL....",
    "DB.BBBBBBBBBBBBBBBBLL.....",
    ".DBBBBBBBBBBBBDDBBBBBBB...",
    "..DBBBBBBBBBBBDBBBBBBBBB..",
    "...DDBBBBBBBBBDDBBBBBBBB..",
    "............DDDD...BBBB...",
    "............DDDD...BBBB...",
    "............DDDDD..BBBBB..",
]

BABY_TRIKE = [
    "......RFFR.....",
    ".....FFBBBB.N..",
    ".....FBBWEBN...",
    "..BBBFFBEEBB.N.",
    ".BBBBBFBBBBBN..",
    "DBBBBBBBBLL....",
    ".BBBBBBBB......",
]
BABY_RAPTOR = [
    ".......BBBBB..",
    ".......BWEBBB.",
    ".......BEEBB..",
    "......SBBLL...",
    "S....SBBBL....",
    "BB..SBBBBL....",
    ".BBBBBBBBL....",
    "..BBBBBBL.....",
]
BABY_TREX = [
    ".......BBBBB..",
    "......BBWEBBB.",
    "......BBEEBBB.",
    "......BBBKKK..",
    "D....aAALLL...",
    "DB..BBALL.B...",
    ".DBBBBBLLB....",
    "..DBBBBBL.....",
]
BABY_PTERO = [
    "SS.BBBB......",
    ".SSBWEB......",
    "...BEEBYYYY..",
    "...BBBBYYY...",
    "...BBL.......",
    ".BBBLL.......",
    "DBBBL........",
    "D.D..........",
]
