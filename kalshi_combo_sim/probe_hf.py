import duckdb

con = duckdb.connect()
con.execute("INSTALL httpfs; LOAD httpfs;")

base = "https://huggingface.co/datasets/TrevorJS/kalshi-trades/resolve/main"
for idx in [11, 12, 13, 14, 15]:
   fname = f"trades-00{idx}.parquet"
   url = f"{base}/{fname}"
   row = con.execute(
      f"""
      SELECT
         MIN(created_time),
         MAX(created_time),
         COUNT(*),
         COUNT(*) FILTER (WHERE ticker LIKE 'KXMVE%'),
         COUNT(*) FILTER (WHERE ticker LIKE 'KXNFL%')
      FROM '{url}'
      """
   ).fetchone()
   print(f"{fname}: min={row[0]} max={row[1]} total={row[2]:,} combos={row[3]:,} nfl={row[4]:,}")
