import React, { useMemo } from "react";
import { View } from "react-native";
import { Text } from "./Typography";
import Svg, { Line, Rect } from "react-native-svg";
import type { Candle } from "@qoin/core";

const MAX_RENDERED_CANDLES = 180;

function aggregateCandles(source: Candle[], limit: number): Candle[] {
  if (source.length <= limit) return source;
  const bucketSize = Math.ceil(source.length / limit);
  const result: Candle[] = [];
  for (let start = 0; start < source.length; start += bucketSize) {
    const bucket = source.slice(start, start + bucketSize);
    const first = bucket[0];
    const last = bucket[bucket.length - 1];
    result.push({
      time: first.time,
      open: first.open,
      high: Math.max(...bucket.map(candle => candle.high)),
      low: Math.min(...bucket.map(candle => candle.low)),
      close: last.close,
      volume: bucket.reduce((total, candle) => total + (candle.volume || 0), 0),
    });
  }
  return result;
}

// Compact native SVG chart. Large history responses are aggregated into OHLC
// buckets so mobile never attempts to mount tens of thousands of SVG elements.
export function CandleChart({ candles, width = 340, height = 220 }: { candles: Candle[]; width?: number; height?: number }) {
  const visibleCandles = useMemo(() => aggregateCandles(candles, MAX_RENDERED_CANDLES), [candles]);
  if (!visibleCandles.length) return <View style={{width,height,alignItems:"center",justifyContent:"center",backgroundColor:"transparent"}}><Text style={{color:"#848E9C",fontSize:11}}>No historical candles are available yet.</Text></View>;
  const padding = 12;
  let min = Number.POSITIVE_INFINITY;
  let max = Number.NEGATIVE_INFINITY;
  for (const candle of visibleCandles) {
    if (Number.isFinite(candle.low)) min = Math.min(min, candle.low);
    if (Number.isFinite(candle.high)) max = Math.max(max, candle.high);
  }
  if (!Number.isFinite(min) || !Number.isFinite(max)) return <View style={{width,height,alignItems:"center",justifyContent:"center"}}><Text style={{color:"#848E9C",fontSize:11}}>Historical candle values are unavailable.</Text></View>;
  const range = max - min || Math.max(Math.abs(max) * 0.0001, 1e-8);
  const chartH = Math.max(1, height - padding * 2);
  const slotW = (width - padding * 2) / visibleCandles.length;
  const bodyW = Math.max(1.5, slotW * 0.6);
  const y = (value: number) => padding + (1 - (value - min) / range) * chartH;

  return (
    <View style={{width,height,overflow:"hidden",backgroundColor:"transparent"}}>
      <Svg width={width} height={height} style={{backgroundColor:"transparent"}} opacity={0.94}>
        {visibleCandles.map((candle, index) => {
          const x = padding + index * slotW + slotW / 2;
          const up = candle.close >= candle.open;
          const color = up ? "#0ECB81" : "#F6465D";
          const bodyTop = y(Math.max(candle.open, candle.close));
          const bodyBottom = y(Math.min(candle.open, candle.close));
          return (
            <React.Fragment key={candle.time}>
              <Line x1={x} x2={x} y1={y(candle.high)} y2={y(candle.low)} stroke={color} strokeWidth={1} />
              <Rect x={x - bodyW / 2} y={bodyTop} width={bodyW} height={Math.max(1, bodyBottom - bodyTop)} fill={color} />
            </React.Fragment>
          );
        })}
      </Svg>
    </View>
  );
}
