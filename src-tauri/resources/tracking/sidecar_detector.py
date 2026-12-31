#!/usr/bin/env python3
"""JSON-RPC stdin/stdout detector used when the ONNX Runtime native library is missing.

Request (one JSON object per line):
  {"jsonrpc":"2.0","id":1,"method":"detect","params":{
      "width":W,"height":H,"rgb_b64":"...","descriptor":{...},"resources_dir":"..."}}

Response:
  {"jsonrpc":"2.0","id":1,"result":{"detections":[
      {"bbox":{"x":0.1,"y":0.2,"w":0.3,"h":0.4},"class_id":0,"confidence":0.9}]}}
"""
from __future__ import annotations

import base64
import json
import math
import os
import sys

SESSION = None
DESCRIPTOR = None
RESOURCES_DIR = None


def _resize_bilinear(rgb, sw, sh, dw, dh):
    if sw == dw and sh == dh:
        return list(rgb)
    dst = [0] * (dw * dh * 3)
    for y in range(dh):
        fy = (y + 0.5) * (sh / dh) - 0.5
        y0 = int(max(0, min(sh - 1, fy // 1)))
        y1 = min(y0 + 1, sh - 1)
        wy = max(0.0, min(1.0, fy - y0))
        for x in range(dw):
            fx = (x + 0.5) * (sw / dw) - 0.5
            x0 = int(max(0, min(sw - 1, fx // 1)))
            x1 = min(x0 + 1, sw - 1)
            wx = max(0.0, min(1.0, fx - x0))
            for c in range(3):
                p00 = rgb[(y0 * sw + x0) * 3 + c]
                p10 = rgb[(y0 * sw + x1) * 3 + c]
                p01 = rgb[(y1 * sw + x0) * 3 + c]
                p11 = rgb[(y1 * sw + x1) * 3 + c]
                v = (
                    p00 * (1.0 - wx) * (1.0 - wy)
                    + p10 * wx * (1.0 - wy)
                    + p01 * (1.0 - wx) * wy
                    + p11 * wx * wy
                )
                dst[(y * dw + x) * 3 + c] = int(max(0, min(255, round(v))))
    return dst


def _letterbox(rgb, src_w, src_h, dst_w, dst_h, pad_value):
    scale = min(dst_w / src_w, dst_h / src_h)
    new_w = max(1, int(round(src_w * scale)))
    new_h = max(1, int(round(src_h * scale)))
    resized = _resize_bilinear(rgb, src_w, src_h, new_w, new_h)
    out = [pad_value] * (dst_w * dst_h * 3)
    for y in range(min(new_h, dst_h)):
        for x in range(min(new_w, dst_w)):
            si = (y * new_w + x) * 3
            di = (y * dst_w + x) * 3
            out[di : di + 3] = resized[si : si + 3]
    return out, scale, 0, 0, new_w, new_h


def _stretch(rgb, src_w, src_h, dst_w, dst_h):
    return _resize_bilinear(rgb, src_w, src_h, dst_w, dst_h)


def preprocess(rgb, width, height, desc):
    inp = desc["input"]
    dst_w, dst_h = int(inp["width"]), int(inp["height"])
    pad = int(inp.get("pad_value", 114))
    resize = inp.get("resize", "letterbox")
    if resize == "stretch":
        pixels = _stretch(rgb, width, height, dst_w, dst_h)
        meta = {"mode": "stretch", "src_w": width, "src_h": height, "dst_w": dst_w, "dst_h": dst_h}
    else:
        pixels, scale, pad_x, pad_y, _, _ = _letterbox(rgb, width, height, dst_w, dst_h, pad)
        meta = {
            "mode": "letterbox",
            "scale": scale,
            "pad_x": pad_x,
            "pad_y": pad_y,
            "src_w": width,
            "src_h": height,
        }
    color = inp.get("color", "bgr")
    if color == "bgr":
        for i in range(0, len(pixels), 3):
            pixels[i], pixels[i + 2] = pixels[i + 2], pixels[i]
    scale_v = float(inp.get("scale", 1.0))
    mean = inp.get("mean", [0, 0, 0])
    std = inp.get("std", [1, 1, 1])
    layout = inp.get("layout", "nchw")
    if layout == "nhwc":
        tensor = [0.0] * (dst_w * dst_h * 3)
        for i in range(dst_w * dst_h):
            for c in range(3):
                v = pixels[i * 3 + c] * scale_v
                tensor[i * 3 + c] = (v - float(mean[c])) / float(std[c])
        return tensor, meta
    chw = [0.0] * (3 * dst_w * dst_h)
    for y in range(dst_h):
        for x in range(dst_w):
            i = (y * dst_w + x) * 3
            for c in range(3):
                v = pixels[i + c] * scale_v
                chw[c * dst_w * dst_h + y * dst_w + x] = (v - float(mean[c])) / float(std[c])
    return chw, meta


def _nms(boxes, iou_thr):
    boxes = sorted(boxes, key=lambda b: b["confidence"], reverse=True)
    keep = []
    while boxes:
        best = boxes.pop(0)
        keep.append(best)
        boxes = [
            b
            for b in boxes
            if b["class_id"] != best["class_id"] or _iou(best["bbox"], b["bbox"]) <= iou_thr
        ]
    return keep


def _iou(a, b):
    ax2, ay2 = a["x"] + a["w"], a["y"] + a["h"]
    bx2, by2 = b["x"] + b["w"], b["y"] + b["h"]
    ix1, iy1 = max(a["x"], b["x"]), max(a["y"], b["y"])
    ix2, iy2 = min(ax2, bx2), min(ay2, by2)
    iw, ih = max(0.0, ix2 - ix1), max(0.0, iy2 - iy1)
    inter = iw * ih
    union = a["w"] * a["h"] + b["w"] * b["h"] - inter
    return 0.0 if union <= 0 else inter / union


def _map_box(x1, y1, x2, y2, meta):
    if meta["mode"] == "letterbox":
        scale = meta["scale"] or 1.0
        x1 = (x1 - meta["pad_x"]) / scale
        y1 = (y1 - meta["pad_y"]) / scale
        x2 = (x2 - meta["pad_x"]) / scale
        y2 = (y2 - meta["pad_y"]) / scale
        fw, fh = meta["src_w"], meta["src_h"]
    else:
        fw, fh = meta["dst_w"], meta["dst_h"]
        x1 = x1 * meta["src_w"] / fw
        x2 = x2 * meta["src_w"] / fw
        y1 = y1 * meta["src_h"] / fh
        y2 = y2 * meta["src_h"] / fh
        fw, fh = meta["src_w"], meta["src_h"]
    x1 = min(max(x1, 0.0), fw)
    y1 = min(max(y1, 0.0), fh)
    x2 = min(max(x2, 0.0), fw)
    y2 = min(max(y2, 0.0), fh)
    w = max(0.0, x2 - x1)
    h = max(0.0, y2 - y1)
    return {
        "x": x1 / fw if fw else 0.0,
        "y": y1 / fh if fh else 0.0,
        "w": w / fw if fw else 0.0,
        "h": h / fh if fh else 0.0,
    }


def decode_yolo_anchor_free(tensor, desc, meta):
    # tensor: [1, N, 5+C] raw YOLOX
    _, n, c = tensor.shape
    num_classes = int(desc["decoder"].get("num_classes", c - 5))
    strides = desc["decoder"].get("strides", [8, 16, 32])
    inp_h, inp_w = int(desc["input"]["height"]), int(desc["input"]["width"])
    decoded = bool(desc["decoder"].get("decoded_in_model", False))
    conf_thr = float(desc["thresholds"]["confidence"])
    keep_ids = set(desc["classes"].get("keep_ids") or desc["classes"]["person_ids"])
    grids = []
    for stride in strides:
        hs, ws = inp_h // stride, inp_w // stride
        for gy in range(hs):
            for gx in range(ws):
                grids.append((gx, gy, stride))
    dets = []
    data = tensor[0]
    for i in range(min(n, len(grids) if not decoded else n)):
        row = data[i]
        obj = float(row[4])
        cls_scores = row[5 : 5 + num_classes]
        cls_id = int(max(range(num_classes), key=lambda k: cls_scores[k]))
        score = obj * float(cls_scores[cls_id])
        if score < conf_thr or cls_id not in keep_ids:
            continue
        cx, cy, w, h = float(row[0]), float(row[1]), float(row[2]), float(row[3])
        if not decoded:
            gx, gy, stride = grids[i]
            cx = (cx + gx) * stride
            cy = (cy + gy) * stride
            w = math.exp(w) * stride
            h = math.exp(h) * stride
        dets.append(
            {
                "bbox": _map_box(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2, meta),
                "class_id": cls_id,
                "confidence": score,
            }
        )
    return _nms(dets, float(desc["decoder"].get("nms_iou", 0.45)))


def _softmax(xs):
    m = max(xs)
    ex = [math.exp(x - m) for x in xs]
    s = sum(ex) or 1.0
    return [v / s for v in ex]


def decode_nanodet_gfl(tensor, desc, meta):
    _, n, c = tensor.shape
    num_classes = int(desc["decoder"].get("num_classes", 80))
    reg_max = int(desc["decoder"].get("reg_max", 7))
    strides = desc["decoder"].get("strides", [8, 16, 32, 64])
    inp_h, inp_w = int(desc["input"]["height"]), int(desc["input"]["width"])
    conf_thr = float(desc["thresholds"]["confidence"])
    keep_ids = set(desc["classes"].get("keep_ids") or desc["classes"]["person_ids"])
    centers = []
    for stride in strides:
        hs = math.ceil(inp_h / stride)
        ws = math.ceil(inp_w / stride)
        for gy in range(hs):
            for gx in range(ws):
                centers.append((gx * stride, gy * stride, stride))
    dets = []
    data = tensor[0]
    bins = reg_max + 1
    for i in range(min(n, len(centers))):
        row = data[i]
        cls_scores = row[:num_classes]
        cls_id = int(max(range(num_classes), key=lambda k: cls_scores[k]))
        score = float(cls_scores[cls_id])
        if score < conf_thr or cls_id not in keep_ids:
            continue
        dist = []
        for side in range(4):
            logits = [float(row[num_classes + side * bins + b]) for b in range(bins)]
            prob = _softmax(logits)
            dist.append(sum(b * prob[b] for b in range(bins)))
        cx, cy, stride = centers[i]
        l, t, r, btm = [d * stride for d in dist]
        dets.append(
            {
                "bbox": _map_box(cx - l, cy - t, cx + r, cy + btm, meta),
                "class_id": cls_id,
                "confidence": score,
            }
        )
    return _nms(dets, float(desc["decoder"].get("nms_iou", 0.6)))


def decode_yolo_e2e(tensor, desc, meta):
    # (N, K, 6) => x1,y1,x2,y2,score,class
    conf_thr = float(desc["thresholds"]["confidence"])
    keep_ids = set(desc["classes"].get("keep_ids") or desc["classes"]["person_ids"])
    rows = tensor[0] if tensor.ndim == 3 else tensor
    dets = []
    for row in rows:
        score = float(row[4])
        cls_id = int(row[5])
        if score < conf_thr or cls_id not in keep_ids:
            continue
        dets.append(
            {
                "bbox": _map_box(float(row[0]), float(row[1]), float(row[2]), float(row[3]), meta),
                "class_id": cls_id,
                "confidence": score,
            }
        )
    return dets


def ensure_session(desc, resources_dir):
    global SESSION, DESCRIPTOR, RESOURCES_DIR
    if SESSION is not None and DESCRIPTOR == desc:
        return
    import numpy as np  # noqa: F401
    import onnxruntime as ort

    model_path = desc["model_path"]
    if not os.path.isabs(model_path):
        model_path = os.path.join(resources_dir, model_path)
    if not os.path.isfile(model_path):
        raise FileNotFoundError(f"model file missing: {model_path}")
    SESSION = ort.InferenceSession(model_path, providers=["CPUExecutionProvider"])
    DESCRIPTOR = desc
    RESOURCES_DIR = resources_dir


def detect(params):
    import numpy as np

    desc = params["descriptor"]
    resources_dir = params.get("resources_dir") or os.path.dirname(os.path.abspath(__file__))
    ensure_session(desc, resources_dir)
    width, height = int(params["width"]), int(params["height"])
    rgb = base64.b64decode(params["rgb_b64"])
    if len(rgb) != width * height * 3:
        raise ValueError("rgb_b64 length does not match width*height*3")
    chw, meta = preprocess(rgb, width, height, desc)
    inp_w, inp_h = int(desc["input"]["width"]), int(desc["input"]["height"])
    layout = desc["input"].get("layout", "nchw")
    if layout == "nhwc":
        tensor = np.asarray(chw, dtype=np.float32).reshape(1, inp_h, inp_w, 3)
    else:
        tensor = np.asarray(chw, dtype=np.float32).reshape(1, 3, inp_h, inp_w)
    input_name = SESSION.get_inputs()[0].name
    outputs = SESSION.run(None, {input_name: tensor})
    kind = desc["decoder"]["kind"]
    if kind == "yolo_anchor_free":
        return decode_yolo_anchor_free(outputs[0], desc, meta)
    if kind == "nanodet_gfl":
        return decode_nanodet_gfl(outputs[0], desc, meta)
    if kind == "yolo_e2e":
        return decode_yolo_e2e(outputs[0], desc, meta)
    if kind == "detr_set":
        return decode_detr_set(outputs, desc, meta)
    raise ValueError(f"sidecar does not decode {kind}")


def decode_detr_set(outputs, desc, meta):
    conf_thr = float(desc["thresholds"]["confidence"])
    keep_ids = set(desc["classes"].get("keep_ids") or desc["classes"]["person_ids"])
    fmt = desc["decoder"].get("box_format") or "cxcywh_norm"
    inp_w, inp_h = int(desc["input"]["width"]), int(desc["input"]["height"])
    dets = []
    if len(outputs) >= 3:
        boxes, scores, labels = outputs[0], outputs[1], outputs[2]
        n = boxes.shape[-2] if boxes.ndim >= 2 else len(boxes)
        for i in range(n):
            score = float(scores.reshape(-1)[i])
            cls_id = int(round(float(labels.reshape(-1)[i])))
            if score < conf_thr or cls_id not in keep_ids:
                continue
            b = [float(v) for v in boxes.reshape(-1, 4)[i]]
            x1, y1, x2, y2 = _to_xyxy(b, fmt, inp_w, inp_h)
            dets.append({"bbox": _map_box(x1, y1, x2, y2, meta), "class_id": cls_id, "confidence": score})
        return dets
    rows = outputs[0][0] if outputs[0].ndim == 3 else outputs[0]
    for row in rows:
        score = float(row[4])
        cls_id = int(round(float(row[5])))
        if score < conf_thr or cls_id not in keep_ids:
            continue
        x1, y1, x2, y2 = _to_xyxy([float(row[0]), float(row[1]), float(row[2]), float(row[3])], fmt, inp_w, inp_h)
        dets.append({"bbox": _map_box(x1, y1, x2, y2, meta), "class_id": cls_id, "confidence": score})
    return dets


def _to_xyxy(b, fmt, w, h):
    if fmt == "xyxy_px":
        return b[0], b[1], b[2], b[3]
    if fmt == "cxcywh_px":
        cx, cy, bw, bh = b
        return cx - bw * 0.5, cy - bh * 0.5, cx + bw * 0.5, cy + bh * 0.5
    cx, cy, bw, bh = b
    return (cx - bw * 0.5) * w, (cy - bh * 0.5) * h, (cx + bw * 0.5) * w, (cy + bh * 0.5) * h


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        req_id = None
        try:
            req = json.loads(line)
            req_id = req.get("id")
            method = req.get("method")
            if method == "ping":
                result = {"ok": True}
            elif method == "load":
                params = req.get("params") or {}
                desc = params["descriptor"]
                resources_dir = params.get("resources_dir") or os.path.dirname(os.path.abspath(__file__))
                ensure_session(desc, resources_dir)
                result = {"ok": True}
            elif method == "detect":
                result = {"detections": detect(req.get("params") or {})}
            else:
                raise ValueError(f"unknown method {method}")
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "result": result}) + "\n")
            sys.stdout.flush()
        except Exception as exc:  # noqa: BLE001 — sidecar must stay alive and report
            err = {"jsonrpc": "2.0", "id": req_id, "error": {"code": -32000, "message": str(exc)}}
            sys.stdout.write(json.dumps(err) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
