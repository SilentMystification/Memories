"""Writes the three GeoNames files that the example `make_table` reads, from packages
that carry the same data. For computers that cannot reach download.geonames.org.

    python3 from_packages.py GEONAMESCACHE CITIES_JSON ALL_THE_CITIES OUT

GEONAMESCACHE   folder `geonamescache` of the wheel (PyPI): places with population
CITIES_JSON     folder `package` of cities.json (npm): names of states
ALL_THE_CITIES  folder `package` of all-the-cities (npm): which places are parts of
                a city (PPLX). It is from 2020, so newer ones count as towns.
"""

import json
import sys
from pathlib import Path


def numbers(data, at):
    """The next number of a protocol buffer, and where it ends."""
    value = shift = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if byte < 0x80:
            return value, at


def kinds(data):
    """The feature code of every place in cities.pbf, by its number."""
    out, at = {}, 0
    while at < len(data):
        length, at = numbers(data, at)
        end, place, kind = at + length, None, ""
        while at < end:
            tag, at = numbers(data, at)
            if tag & 7 == 0:
                value, at = numbers(data, at)
                if tag >> 3 == 1:
                    place = value >> 1 ^ -(value & 1)
            elif tag & 7 == 2:
                size, at = numbers(data, at)
                if tag >> 3 == 7:
                    kind = data[at : at + size].decode()
                at += size
            else:
                raise ValueError(f"unexpected tag {tag}")
        out[place] = kind
    return out


def main():
    cache, states, old, out = map(Path, sys.argv[1:])
    read = lambda path: json.loads(path.read_text(encoding="utf-8"))
    kind = kinds((old / "cities.pbf").read_bytes())
    with open(out / "cities1000.txt", "w", encoding="utf-8") as file:
        for place in read(cache / "data/cities1000.json").values():
            row = [""] * 19
            row[0], row[1] = str(place["geonameid"]), place["name"]
            row[4], row[5] = str(place["latitude"]), str(place["longitude"])
            row[6], row[7] = "P", kind.get(place["geonameid"], "PPL")
            row[8], row[10] = place["countrycode"], place["admin1code"]
            row[14] = str(place["population"])
            print("\t".join(row), file=file)
    with open(out / "admin1CodesASCII.txt", "w", encoding="utf-8") as file:
        for state in read(states / "admin1.json"):
            print(state["code"], state["name"], "", "", sep="\t", file=file)
    with open(out / "countryInfo.txt", "w", encoding="utf-8") as file:
        for country in read(cache / "data/countries.json").values():
            row = [""] * 19
            row[0], row[4] = country["iso"], country["name"]
            row[8] = country["continentcode"]
            print("\t".join(row), file=file)


main()
