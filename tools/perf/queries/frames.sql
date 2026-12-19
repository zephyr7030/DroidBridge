-- Frames of each DroidBridge process from FrameTimeline, with duration percentiles (ms).
with f as (
  select p.name, a.dur, a.jank_type,
    row_number() over (partition by p.upid order by a.dur) as rn,
    count(*) over (partition by p.upid) as n
  from actual_frame_timeline_slice a join process p using (upid)
  where p.name like '%droidbridge%'
)
select name, n as frames, sum(jank_type != 'None') as janky,
  round(min(case when rn >= n * 0.5 then dur end) / 1e6, 1) as p50_ms,
  round(min(case when rn >= n * 0.9 then dur end) / 1e6, 1) as p90_ms,
  round(min(case when rn >= n * 0.99 then dur end) / 1e6, 1) as p99_ms,
  round(max(dur) / 1e6, 1) as max_ms
from f group by name;
