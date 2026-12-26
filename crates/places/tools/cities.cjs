// Prints the cities for make_map.mjs, from the package all-the-cities 3.1.0 of npm, which
// needs its package pbf 3 beside it: node cities.cjs FOLDER > cities.jsonl
const cities = require(require('path').resolve(process.argv[2]));
for (const { name, featureCode, population, loc } of cities) {
  // Parts of a city would be named twice.
  if (['PPLX', 'PPLH', 'PPLQ', 'PPLW'].includes(featureCode)) continue;
  const [longitude, latitude] = loc.coordinates;
  console.log(JSON.stringify([name, latitude, longitude, population, featureCode === 'PPLC']));
}
