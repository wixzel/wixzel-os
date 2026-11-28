#!/bin/sh
# A stand-in for `wx do --events` (m2-orchestrator.md), for driving the ask
# bar on headless Sway: one plan that needs approval, then an answer.
printf '%s\n' '{"event":"plan","id":7,"agent":"orchestrator","effect_class":"local_write","steps":[{"capability":"fs.create_directory","input":{"location":"documents","name":"invoices"}},{"capability":"fs.rename","input":{"from":"~/Downloads/march.pdf","to":"~/Documents/invoices/march.pdf"}}],"flags":[{"step":1,"sink":"from","value":"march.pdf","why":"Name from a downloaded file"}]}'
read -r line
case "$line" in
  "allow 7")
    printf '{"event":"answered","id":7,"allowed":true}\n'
    sleep 1
    echo "Made ~/Documents/invoices and moved march.pdf into it."
    exit 0 ;;
  *) echo "wx: the plan wasn't run" >&2; exit 1 ;;
esac
