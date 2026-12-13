#!/bin/sh
# 計画 4a の確認 (設計書 2026-12-13-zettelist-sources-design.md の「最初のタスク: Omnigraph の確認」)。使い捨て。
# 自分で空のグラフとサーバー (127.0.0.1:8091) を立て、最後に止める。運用のサーバー (8080) には触れない。
# nix develop の中で、リポジトリの schema/ を使って実行する。
set -u
cd "$(dirname "$0")"
ROOT="$PWD/.check4"
rm -rf "$ROOT"; mkdir -p "$ROOT/data" "$ROOT/home" "$ROOT/tmp"
export OMNIGRAPH_HOME="$ROOT/home" OLLAMA_API_KEY=ollama
TMP="$ROOT/tmp"
cat > "$ROOT/operator.yaml" <<EOF
version: 1
targets:
  local:
    kind: server
    endpoint: http://127.0.0.1:8091
    auth: {provider: anonymous}
    default_graph: zettelkasten
EOF
OG="omnigraph --operator-config $ROOT/operator.yaml --target local"

say() { printf '\n==== %s\n' "$*"; }
quiet() { grep -v '^target' | tr -d '\n' | head -c 500; echo; }

# サーバーを立てる
omnigraph cluster apply --target "$ROOT/data" --config ../schema --as check --json > "$TMP/apply" 2>&1 || { cat "$TMP/apply"; exit 1; }
lock=$(omnigraph cluster status --target "$ROOT/data" --json 2>/dev/null | jq -r '.. | .lock_id? // empty' | head -1)
[ -n "$lock" ] && omnigraph cluster force-unlock "$lock" --target "$ROOT/data" > /dev/null 2>&1
omnigraph-server --cluster "file://$ROOT/data" --bind 127.0.0.1:8091 --unauthenticated > "$ROOT/server.log" 2>&1 &
SERVER=$!
trap 'kill $SERVER 2>/dev/null' EXIT
for _ in $(seq 1 50); do $OG query -e 'query q() { match { $s: Source } return { $s.id } }' --json > /dev/null 2>&1 && break; sleep 0.2; done

src() { # $1 id $2 slug $3 title [$4 provenance]
  printf '{"type":"Source","data":{"id":"%s","slug":"%s","title":"%s","kind":"other","input":"%s","provenance":"%s"}}\n' "$1" "$2" "$3" "$1" "${4:-{\}}"
}
lit() { # $1 slug $2 source id
  printf '{"type":"Literature","data":{"slug":"%s","body":"b %s","created":"2026-12-13T10:00:00.000Z"}}\n' "$1" "$1"
  printf '{"edge":"Cites","from":"%s","to":"%s","data":{}}\n' "$1" "$2"
}
load() { # $1 file [$2 branch]
  if [ $# -ge 2 ]; then $OG load --data "$1" --branch "$2" --mode merge --json 2>&1 | quiet
  else $OG load --data "$1" --mode merge --json 2>&1 | quiet; fi
}
mut() { $OG mutate -e "$1" --json 2>&1 | quiet; }
sources_on() { # $1 branch
  $OG query --branch "$1" -e 'query q() { match { $s: Source } return { $s.id as id, $s.slug as slug, $s.title as title, $s.provenance as prov } order { $s.id } }' --json 2>/dev/null | jq -c '.rows'
}
cites_on() {
  $OG query --branch "$1" -e 'query q() { match { $l: Literature $l cites $s } return { $l.slug as lit, $s.id as src } order { $l.slug } }' --json 2>/dev/null | jq -c '.rows'
}
diff_review() { $OG branch diff review --into main --json 2>&1 | grep -v '^target' | jq -c '.' 2>/dev/null | head -c 800; echo; }

say "0. 準備: main に仮の Source s1 s2 s3 と、それを指す Literature を入れ、review を作る"
{ src isbn:1 "" isbn:1; src isbn:2 "" isbn:2; src isbn:3 "" isbn:3; lit l1 isbn:1; lit l2 isbn:2; lit l3 isbn:3; } > "$TMP/base.jsonl"
load "$TMP/base.jsonl"
mut 'branch create review from main'
sources_on main

say "1. review で s1 の項目を書き換え、review を main にマージすると main の値が変わるか"
src isbn:1 suzuki2019 'ノートの技法' '{\"title\":\"openBD\"}' > "$TMP/s1.jsonl"
load "$TMP/s1.jsonl" review
echo "review:"; sources_on review
echo "diff:"; diff_review
mut 'branch merge review into main'
echo "main:"; sources_on main
echo "main の Cites (変わらないはず):"; cites_on main

say "2. review の s2 を書き換えてから main と同じ値に書き戻すと、差分が消えるか"
mut 'branch merge main into review'
src isbn:2 tanaka2020 '題2' > "$TMP/s2.jsonl"; load "$TMP/s2.jsonl" review
echo "diff (書き換え後):"; diff_review
src isbn:2 "" isbn:2 > "$TMP/s2b.jsonl"; load "$TMP/s2b.jsonl" review
echo "diff (書き戻し後):"; diff_review
mut 'branch merge review into main'
echo "main (s2 は仮のまま):"; sources_on main

say "3. review で s3 を書き換えたあと、main で s3 に新しい Cites が増えても、取り込みで review の値が残るか"
mut 'branch merge main into review'
src isbn:3 sato2021 '題3' > "$TMP/s3.jsonl"; load "$TMP/s3.jsonl" review
lit l4 isbn:3 > "$TMP/l4.jsonl"; load "$TMP/l4.jsonl"
echo "merge main into review:"; mut 'branch merge main into review'
echo "review:"; sources_on review
echo "review の Cites:"; cites_on review

say "4. (3 の続き) main で s3 を書き換えていなければ、review を main にマージしても衝突しないか"
mut 'branch merge review into main'
echo "main:"; sources_on main

say "5a. review と main の両方で同じ Source (s4) を書き換えたとき"
{ src isbn:4 "" isbn:4; lit l5 isbn:4; } > "$TMP/s4.jsonl"; load "$TMP/s4.jsonl"
mut 'branch merge main into review'
src isbn:4 review2022 'review の題' > "$TMP/s4r.jsonl"; load "$TMP/s4r.jsonl" review
src isbn:4 main2022 'main の題' > "$TMP/s4m.jsonl"; load "$TMP/s4m.jsonl"
echo "merge main into review:"; mut 'branch merge main into review'
echo "review:"; sources_on review
echo "merge review into main:"; mut 'branch merge review into main'
echo "main:"; sources_on main

say "5b. review だけで書き換えた Source (s5) を、main で消したとき"
{ src isbn:5 "" isbn:5; lit l6 isbn:5; } > "$TMP/s5.jsonl"; load "$TMP/s5.jsonl"
mut 'branch merge main into review'
src isbn:5 gone2023 '消える題' > "$TMP/s5r.jsonl"; load "$TMP/s5r.jsonl" review
$OG mutate -e 'query d($s: String) { delete Literature where slug = $s }' --params '{"s":"l6"}' --json 2>&1 | quiet
$OG mutate -e 'query d($s: String) { delete Source where id = $s }' --params '{"s":"isbn:5"}' --json 2>&1 | quiet
echo "main:"; sources_on main
echo "merge main into review:"; mut 'branch merge main into review'
echo "review:"; sources_on review
echo "参考: review からも s5 を消してから取り込む"
$OG mutate --branch review -e 'query d($s: String) { delete Source where id = $s }' --params '{"s":"isbn:5"}' --json 2>&1 | quiet
echo "merge main into review:"; mut 'branch merge main into review'
echo "review:"; sources_on review

say "5c. 5a の衝突を、review の s4 を main と同じ値に書き戻して解けるか"
src isbn:4 main2022 'main の題' > "$TMP/s4fix.jsonl"; load "$TMP/s4fix.jsonl" review
echo "merge main into review:"; mut 'branch merge main into review'
echo "review:"; sources_on review
echo "merge review into main:"; mut 'branch merge review into main'

say "5d. review だけで書き換えた Source (s6) を、main で消したとき (5b を衝突なしでやり直す)"
{ src isbn:6 "" isbn:6; lit l7 isbn:6; } > "$TMP/s6.jsonl"; load "$TMP/s6.jsonl"
mut 'branch merge main into review'
src isbn:6 gone2024 '消える題' > "$TMP/s6r.jsonl"; load "$TMP/s6r.jsonl" review
$OG mutate -e 'query d($s: String) { delete Literature where slug = $s }' --params '{"s":"l7"}' --json 2>&1 | quiet
$OG mutate -e 'query d($s: String) { delete Source where id = $s }' --params '{"s":"isbn:6"}' --json 2>&1 | quiet
echo "merge main into review:"; mut 'branch merge main into review'
echo "review:"; sources_on review
echo "参考: review からも s6 (と l7) を消してから取り込む"
$OG mutate --branch review -e 'query d($s: String) { delete Literature where slug = $s }' --params '{"s":"l7"}' --json 2>&1 | quiet
$OG mutate --branch review -e 'query d($s: String) { delete Source where id = $s }' --params '{"s":"isbn:6"}' --json 2>&1 | quiet
echo "merge main into review:"; mut 'branch merge main into review'
echo "review:"; sources_on review
