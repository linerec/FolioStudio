const assert = require('node:assert/strict');
const loadRendererTs = require('./load-renderer-ts.cjs');
const { defaultStops, ramp } = loadRendererTs('features/color/gradient-ramp.ts');

const swatches = [
  { id: 'Color/Paper', rgb: [250, 245, 240] },
  { id: 'Color/Black', rgb: [12, 16, 20] },
];
assert.equal(ramp(defaultStops, swatches), 'linear-gradient(90deg, rgb(250,245,240) 0%,rgb(12,16,20) 100%)');
assert.equal(ramp([], swatches), 'linear-gradient(90deg, )');
const stops = [
  { color: 'Color/Black', location: 75.5, midpoint: 40 },
  { color: 'Color/Missing', location: 25, midpoint: 65 },
];
assert.equal(ramp(stops, swatches), 'linear-gradient(90deg, rgb(12,16,20) 75.5%,rgb(0,0,0) 25%)');
console.log('Gradient ramp: default stops, empty list, stop order and missing colour PASS');
