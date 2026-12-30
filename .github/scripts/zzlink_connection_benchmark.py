"""Summarize explicit ZZDesk connection evidence. Local logs only; no upload.
Never infer a successful path from a checkbox or a candidate proof.
A file with multiple initial connections is reported as ambiguous rather than
silently merging sessions. Compare separate cold/warm and network cohorts.
"""
from __future__ import annotations
import argparse
import datetime as dt
import json
import re
import statistics
from collections import Counter
from pathlib import Path

TS = re.compile(r"^\[(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d(?:\.\d+)? [+-]\d\d:\d\d)\]")
INITIAL = re.compile(r"\b([0-9.]+)(ms|µs|us|s) used to establish ([A-Za-z0-9 /_-]+) connection\b")
SELECTED = re.compile(r"ZZLink initial selected transport=([A-Za-z0-9 /_-]+) direct=(true|false) secured=(true|false) elapsed_ms=(\d+)\b")
CONFIRMED = re.compile(r"ZZLink migration: confirmed route=(QUIC direct|WebRTC direct|relay fallback)\b")
PROBE = re.compile(r"ZZLink QUIC: peer proof candidates=(\d+) sent=(\d+) received=(\d+) learned=(true|false) small_verified=(\d+) mtu1200_verified=(true|false)")
MATRIX = re.compile(r"ZZLink QUIC matrix: local_slot=(\d+) probes=(\d+) received=(\d+) proved_pairs=(\d+) stun_sent=(\d+) stun_verified=(\d+)")
WIRE = re.compile(r"ZZLink QUIC wire: rtt_ms=(\d+) cwnd_bytes=(\d+) udp_tx_bytes_10s=(\d+) udp_rx_bytes_10s=(\d+) sent_packets=(\d+) declared_lost_packets=(\d+) congestion_events=(\d+)")
QSTART = re.compile(r"ZZLink QUIC: opted-in owner candidate (?:cycle=(\d+) )?round=(\d+)")
TECHNIQUE = re.compile(r"ZZLink QUIC: candidate technique=([a-z-]+) cycle=(\d+) round=(\d+)")
MATRIX_EXTRA = re.compile(r"\b(late_authenticated_answers|triggered_checks|candidate_icmp|provisional_multiegress|verified_multiegress)=(\d+)\b")
EXIT = re.compile(r"\bExit io_loop of id=")
APPFLOW = re.compile(r"ZZLink appflow: v4 confirmed active\b")
CLASS = re.compile(r"selected_local_class: Some\(DirectIceClass \{ ipv6: (true|false), kind: (Host|ServerReflexive|PeerReflexive) \}\)")

def timestamp(line: str):
    match = TS.match(line)
    if not match:
        return None
    try:
        # datetime accepts both plain seconds and microseconds.
        return dt.datetime.fromisoformat(match[1])
    except ValueError:
        return None

def ms(number: str, unit: str):
    return float(number) * {"s": 1000, "ms": 1, "µs": .001, "us": .001}[unit]

def read_session(lines: list[str], since: dt.datetime | None = None):
    initial = []
    selected = []
    routes = []
    first_q = None
    first_frames=[]
    wire_samples=[]
    qrounds = proof_packets = responses = verified_stun = 0
    classes = Counter()
    techniques = Counter()
    matrix_extra = Counter()
    cycles = set()
    closed = None
    appflow = False
    for line in lines:
        at = timestamp(line)
        if at is None or (since is not None and at < since):
            continue
        if m := INITIAL.search(line):
            route = m[3].strip()
            initial.append((at, route, ms(m[1], m[2])))
        if m := SELECTED.search(line):
            selected.append((at, m[1].strip(), int(m[4]), m[2] == "true", m[3] == "true"))
        if m := CONFIRMED.search(line):
            routes.append((at, m[1]))
        if m := QSTART.search(line):
            qrounds += 1
            first_q = first_q or at
            cycles.add(int(m[1] or 0))
        if m := TECHNIQUE.search(line):
            techniques[m[1]] += 1
        if EXIT.search(line):
            closed = at
        if APPFLOW.search(line):
            appflow = True
        if m := PROBE.search(line):
            proof_packets += int(m[2]); responses += int(m[3])
        if m := MATRIX.search(line):
            proof_packets += int(m[2]); responses += int(m[3]); verified_stun += int(m[6])
            for key, value in MATRIX_EXTRA.findall(line):
                matrix_extra[key] += int(value)
        if "Received first video frame" in line:first_frames.append(at)
        if m := WIRE.search(line):wire_samples.append(tuple(int(x) for x in m.groups()))
        if m := CLASS.search(line):
            classes[("IPv6" if m[1]=="true" else "IPv4") + "/" + m[2]] += 1
    # A candidate can finish its physical handshake before losing the final
    # authenticated race. The application-selected route is authoritative;
    # legacy candidate log evidence is retained only for old versions.
    if selected:
        if len(selected) != 1:
            return {"status": "ambiguous"}
        initial_at, via, connect_ms, direct_initial, secured = selected[0]
        selection_source = "application_selected"
    else:
        if len(initial) != 1:
            return {"status": "ambiguous" if initial else "no_initial"}
        initial_at, via, connect_ms = initial[0]
        initial_lower = via.lower()
        direct_initial = "direct" in initial_lower and "relay" not in initial_lower
        secured = None
        selection_source = "legacy_candidate_log"
    valid = [(t,r) for t,r in routes if t >= initial_at]
    first_direct = next(((t,r) for t,r in valid if r.endswith("direct")), None)
    any_quic=any(r=="QUIC direct" for _,r in valid)
    any_rtc=any(r=="WebRTC direct" for _,r in valid)
    first_frame=next((t for t in first_frames if t>=initial_at),None)
    return {
        "status":"observed", "initial_route":via, "connect_ms":round(connect_ms, 3),
        "initial_direct":direct_initial,"confirmed_quic":any_quic,"confirmed_webrtc":any_rtc,
        "selection_source":selection_source,"initial_secured":secured,
        "initial_quic":direct_initial and via.lower().startswith("quic"),
        "any_direct":direct_initial or first_direct is not None,
        "any_quic_direct":(direct_initial and via.lower().startswith("quic")) or any_quic,
        "any_webrtc_direct":(direct_initial and via.lower().startswith("webrtc")) or any_rtc,
        "first_frame_after_transport_ms":round((first_frame-initial_at).total_seconds()*1000,3) if first_frame else None,
        "wire_samples":wire_samples,
        "direct_after_initial_ms":round((first_direct[0]-initial_at).total_seconds()*1000,3) if first_direct else None,
        "quic_attempts":qrounds,"quic_probe_requests":proof_packets,"quic_received_datagrams":responses,
        "quic_authenticated_stun_responses":verified_stun,
        "quic_first_confirmed_ms":next((round((t-first_q).total_seconds()*1000,3) for t,r in valid if first_q and t>=first_q and r=="QUIC direct"),None),
        "fallbacks":sum(r=="relay fallback" for _,r in valid),"selected_ice_classes":dict(classes),
        "quic_cycles_observed":len(cycles),
        "quic_techniques":dict(techniques),"matrix_diagnostics":dict(matrix_extra),
        "appflow_confirmed":appflow,
        "closed":closed is not None and closed>=initial_at,
        "duration_ms":round((closed-initial_at).total_seconds()*1000,3) if closed and closed>=initial_at else None,
        "final_route":valid[-1][1] if valid else via,
    }

def read_sequential_sessions(lines, since=None):
    # Explicit application markers only. A second selection before an exit
    # could be a concurrent connection. Fail closed instead of attributing
    # its routes/metrics to the wrong session. Keep legacy fallback for a
    # file without these more authoritative markers.
    starts=[i for i,l in enumerate(lines) if SELECTED.search(l)]
    if not starts:
        return [read_session(lines,since)]
    rows=[]
    for index,start in enumerate(starts):
        end=starts[index+1] if index+1<len(starts) else len(lines)
        segment=lines[start:end]
        if index+1<len(starts) and not any(EXIT.search(l) for l in segment):
            return [{"status":"ambiguous"}]
        exit_indices=[i for i,l in enumerate(segment) if EXIT.search(l)]
        # More than one exit (without an intervening explicit selection)
        # is not safe evidence of strictly sequential activity.
        if len(exit_indices)>1:
            return [{"status":"ambiguous"}]
        if exit_indices:
            segment=segment[:exit_indices[0]+1]
        at=timestamp(segment[0])
        if since is not None and (at is None or at<since):
            continue
        rows.append(read_session(segment,since))
    return rows or [{"status":"no_initial"}]

def summary(rows):
    valid=[r for r in rows if r["status"]=="observed"]
    result={"files":len(rows),"unambiguous_observed":len(valid),
            "ambiguous":sum(r["status"]=="ambiguous" for r in rows),
            "no_initial":sum(r["status"]=="no_initial" for r in rows),
            "unreadable":sum(r["status"]=="unreadable" for r in rows)}
    if not valid:return result
    result["initial_routes"]=dict(Counter(r["initial_route"] for r in valid))
    result["initial_direct_count"]=sum(r["initial_direct"] for r in valid)
    result["application_selected_count"]=sum(r["selection_source"]=="application_selected" for r in valid)
    result["initial_quic_count"]=sum(r["initial_quic"] for r in valid)
    result["any_direct_count"]=sum(r["any_direct"] for r in valid)
    result["any_quic_direct_count"]=sum(r["any_quic_direct"] for r in valid)
    result["any_webrtc_direct_count"]=sum(r["any_webrtc_direct"] for r in valid)
    result["direct_upgrade_quic_count"]=sum(r["confirmed_quic"] for r in valid)
    result["direct_upgrade_webrtc_count"]=sum(r["confirmed_webrtc"] for r in valid)
    result["quic_attempts"]=sum(r["quic_attempts"] for r in valid)
    result["quic_probe_requests"]=sum(r["quic_probe_requests"] for r in valid)
    result["quic_received_datagrams"]=sum(r["quic_received_datagrams"] for r in valid)
    result["quic_authenticated_stun_responses"]=sum(r["quic_authenticated_stun_responses"] for r in valid)
    result["closed_sessions"]=sum(r.get("closed",False) for r in valid)
    result["unclosed_without_direct"]=sum(not r.get("closed",False) and not r["any_direct"] for r in valid)
    result["quic_cycles_observed"]=sum(r.get("quic_cycles_observed",0) for r in valid)
    result["appflow_confirmed_count"]=sum(r.get("appflow_confirmed",False) for r in valid)
    result["final_routes"]=dict(Counter(r.get("final_route",r["initial_route"]) for r in valid))
    result["quic_techniques"]=dict(sum((Counter(r.get("quic_techniques",{})) for r in valid),Counter()))
    result["matrix_diagnostics"]=dict(sum((Counter(r.get("matrix_diagnostics",{})) for r in valid),Counter()))
    wire=[v for r in valid for v in r["wire_samples"]]
    if wire:
        result["quic_wire_observations"]={"n":len(wire),"rtt_median_ms":statistics.median(v[0] for v in wire),"udp_tx_bytes":sum(v[2] for v in wire),"udp_rx_bytes":sum(v[3] for v in wire),"sent_packets":sum(v[4] for v in wire),"declared_lost_packets":sum(v[5] for v in wire),"congestion_events":sum(v[6] for v in wire)}
    for field in ["connect_ms","first_frame_after_transport_ms","direct_after_initial_ms","quic_first_confirmed_ms"]:
        data=sorted(r[field] for r in valid if r[field] is not None)
        if data:
            result[field]={"n":len(data),"median":statistics.median(data),"p95_nearest_rank":data[max(0,(95*len(data)+99)//100-1)]}
    return result

def test():
    def l(seconds,text):return f"[2026-12-29 17:00:{seconds:02d}.100000 +08:00] INFO {text}"
    inputs=[l(0,"2s used to establish TCP relay connection"),l(1,"ZZLink QUIC: opted-in owner candidate round=1"),
            l(2,"ZZLink QUIC matrix: local_slot=0 probes=24 received=12 proved_pairs=1 stun_sent=12 stun_verified=4"),
            l(3,"ZZLink migration: confirmed route=QUIC direct"),l(5,"ZZLink migration: confirmed route=relay fallback")]
    r=read_session(inputs);assert r["confirmed_quic"] and r["quic_first_confirmed_ms"]==2000 and r["quic_authenticated_stun_responses"]==4 and r["fallbacks"]==1
    assert not read_session(inputs[:3])["confirmed_quic"]
    assert read_session(inputs+inputs[:1])["status"]=="ambiguous"
    assert read_session(inputs[1:])["status"]=="no_initial"
    # Losing native provisional handshake must not override selected QUIC.
    chosen = [l(0,"2s used to establish TCP relay connection"),
        l(1,"ZZLink initial selected transport=QUIC direct=true secured=true elapsed_ms=842"),
        l(2,"Received first video frame")]
    r=read_session(chosen)
    assert r["initial_route"]=="QUIC" and r["initial_direct"] and r["initial_quic"]
    assert r["any_quic_direct"] and not r["confirmed_quic"] and r["connect_ms"]==842
    assert r["first_frame_after_transport_ms"]==1000 and r["initial_secured"] is True
    assert summary([r])["application_selected_count"]==1
    assert read_session(chosen+chosen[1:2])["status"]=="ambiguous"
    assert read_session([l(0,"ZZLink initial selected transport=WebRTC/IPv6 direct=true secured=true elapsed_ms=700")])["any_webrtc_direct"]
    sessions=[l(0,"ZZLink initial selected transport=Relay direct=false secured=true elapsed_ms=2000"),
              l(1,"ZZLink QUIC: opted-in owner candidate cycle=0 round=1 (parallel)"),
              l(2,"ZZLink QUIC: candidate technique=short-ice cycle=0 round=1"),
              l(3,"ZZLink QUIC matrix: local_slot=0 probes=24 received=12 proved_pairs=1 stun_sent=12 stun_verified=4 triggered_checks=2 candidate_icmp=1 provisional_multiegress=1 verified_multiegress=1"),
              l(4,"ZZLink QUIC: opted-in owner candidate cycle=1 round=1 (parallel)"),
              l(5,"ZZLink migration: confirmed route=QUIC direct"),
              l(6,"ZZLink appflow: v4 confirmed active role=0 initial_epoch=1"),
              l(7,"Exit io_loop of id=test"),
              l(8,"ZZLink initial selected transport=Relay direct=false secured=true elapsed_ms=2100"),
              l(9,"ZZLink QUIC: opted-in owner candidate cycle=0 round=1")]
    out=read_sequential_sessions(sessions)
    assert len(out)==2 and out[0]["quic_cycles_observed"]==2 and out[0]["appflow_confirmed"]
    assert out[0]["matrix_diagnostics"]["verified_multiegress"]==1
    assert out[0]["closed"] and not out[1]["closed"] and out[0]["final_route"]=="QUIC direct"
    result=summary(out);assert result["unclosed_without_direct"]==1 and result["any_direct_count"]==1
    assert read_sequential_sessions(sessions[:7]+sessions[8:])==[{"status":"ambiguous"}]
    print("benchmark parser self-test PASS")

def main():
    p=argparse.ArgumentParser();p.add_argument("paths",nargs="*");p.add_argument("--since",help="ISO8601 including timezone");p.add_argument("--self-test",action="store_true");p.add_argument("--split-sequential",action="store_true",help="separate strictly sequential application-selected sessions; concurrent files remain ambiguous");args=p.parse_args()
    if args.self_test:test();return
    since=dt.datetime.fromisoformat(args.since) if args.since else None
    if since is not None and since.tzinfo is None:p.error("--since requires timezone")
    files=set()
    for value in args.paths:
        path=Path(value)
        if path.is_file() and path.suffix==".log":files.add(path.resolve())
        elif path.is_dir():files.update(f.resolve() for f in path.rglob("*.log"))
    rows=[]
    for file in sorted(files):
        try:
            lines=file.read_text(encoding="utf-8",errors="replace").splitlines()
            if args.split_sequential:rows.extend(read_sequential_sessions(lines,since))
            else:rows.append(read_session(lines,since))
        except OSError:rows.append({"status":"unreadable"})
    result=summary(rows)
    if args.split_sequential:
        result["source_files"]=len(files)
        result["session_records"]=len(rows)
        result["files"]=len(files)
    print(json.dumps(result,ensure_ascii=False,indent=2))

if __name__=="__main__":main()
