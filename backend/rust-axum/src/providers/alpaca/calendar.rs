//! Embedded NYSE regular-session calendar, 2015–2035.
//! Holiday dates are transcribed from the NYSE annual holiday schedule. Early
//! closes are 13:00 America/New_York; regular closes are 16:00.
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Timelike, Utc, Weekday};

const FIRST_YEAR:i32=2015;
const LAST_YEAR:i32=2035;
const HOLIDAYS:&[&str]=&[
"20150101","20150119","20150216","20150403","20150525","20150703","20150907","20151126","20151225",
"20160101","20160118","20160215","20160325","20160530","20160704","20160905","20161124","20161226",
"20170102","20170116","20170220","20170414","20170529","20170704","20170904","20171123","20171225",
"20180101","20180115","20180219","20180330","20180528","20180704","20180903","20181122","20181225",
"20190101","20190121","20190218","20190419","20190527","20190704","20190902","20191128","20191225",
"20200101","20200120","20200217","20200410","20200525","20200703","20200907","20201126","20201225",
"20210101","20210118","20210215","20210402","20210531","20210705","20210906","20211125","20211224",
"20211231","20220117","20220221","20220415","20220530","20220620","20220704","20220905","20221124","20221226",
"20230102","20230116","20230220","20230407","20230529","20230619","20230704","20230904","20231123","20231225",
"20240101","20240115","20240219","20240329","20240527","20240619","20240704","20240902","20241128","20241225",
"20250101","20250120","20250217","20250418","20250526","20250619","20250704","20250901","20251127","20251225",
"20260101","20260119","20260216","20260403","20260525","20260619","20260703","20260907","20261126","20261225",
"20270101","20270118","20270215","20270326","20270531","20270618","20270705","20270906","20271125","20271224",
"20271231","20280117","20280221","20280414","20280529","20280619","20280704","20280904","20281123","20281225",
"20290101","20290115","20290219","20290330","20290528","20290619","20290704","20290903","20291122","20291225",
"20300101","20300121","20300218","20300419","20300527","20300619","20300704","20300902","20301128","20301225",
"20310101","20310120","20310217","20310411","20310526","20310619","20310704","20310901","20311127","20311225",
"20320101","20320119","20320216","20320326","20320531","20320618","20320705","20320906","20321125","20321224",
"20321231","20330117","20330221","20330415","20330530","20330620","20330704","20330905","20331124","20331226",
"20340102","20340116","20340220","20340407","20340529","20340619","20340704","20340904","20341123","20341225",
"20350101","20350115","20350219","20350323","20350528","20350619","20350704","20350903","20351122","20351225",
];
const EARLY_CLOSES:&[&str]=&[
"20150702","20151127","20151224","20160701","20161125","20170703","20171124",
"20180703","20181123","20181224","20190703","20191129","20191224",
"20200702","20201127","20201224","20210702","20211126","20220701","20221125",
"20230703","20231124","20240703","20241129","20241224","20250703","20251128","20251224",
"20260702","20261127","20261224","20270702","20271126","20280703","20281124",
"20290703","20291123","20291224","20300703","20301129","20301224","20310703","20311128","20311224",
"20320702","20321126","20330701","20331125","20340703","20341124","20350703","20351123","20351224",
];

fn key(date:NaiveDate)->String{date.format("%Y%m%d").to_string()}
fn first_sunday(year:i32,month:u32)->NaiveDate{
 let d=NaiveDate::from_ymd_opt(year,month,1).expect("valid month");
 NaiveDate::from_ymd_opt(year,month,1+(7-d.weekday().num_days_from_sunday())%7).expect("valid Sunday")
}
fn second_sunday(year:i32,month:u32)->NaiveDate{
 first_sunday(year,month).checked_add_signed(Duration::days(7)).expect("valid Sunday")
}
fn dst_bounds(year:i32)->(i64,i64){
 let start=second_sunday(year,3).and_hms_opt(7,0,0).unwrap().and_utc().timestamp_millis();
 let end=first_sunday(year,11).and_hms_opt(6,0,0).unwrap().and_utc().timestamp_millis();
 (start,end)
}
fn eastern_offset(timestamp_ms:i64)->i64{
 let year=DateTime::<Utc>::from_timestamp_millis(timestamp_ms).map(|v|v.year()).unwrap_or(1970);
 let(start,end)=dst_bounds(year);
 if(start..end).contains(&timestamp_ms){-4}else{-5}
}
fn eastern_datetime(timestamp_ms:i64)->Option<NaiveDateTime>{
 Some((DateTime::<Utc>::from_timestamp_millis(timestamp_ms)?+Duration::hours(eastern_offset(timestamp_ms))).naive_utc())
}
fn close_minute(date:NaiveDate)->Option<u32>{
 if date.year()<FIRST_YEAR||date.year()>LAST_YEAR{return None}
 let k=key(date);
 if HOLIDAYS.contains(&k.as_str())||matches!(date.weekday(),Weekday::Sat|Weekday::Sun){return None}
 Some(if EARLY_CLOSES.contains(&k.as_str()){13*60}else{16*60})
}
fn session_bounds(date:NaiveDate)->Option<(NaiveDateTime,NaiveDateTime)>{
 let close=close_minute(date)?;
 Some((date.and_hms_opt(9,30,0)?,date.and_hms_opt(close/60,close%60,0)?))
}
fn local_to_utc(local:NaiveDateTime)->Option<i64>{
 for offset in [-4_i64,-5_i64]{
  let candidate=(local-Duration::hours(offset)).and_utc().timestamp_millis();
  if eastern_offset(candidate)==offset{return Some(candidate)}
 }
 None
}

/// Completed 5-minute bars only: close times 09:35–16:00, or 09:35–13:00
/// on an embedded early-close date, in America/New_York with DST transitions.
pub(crate) fn is_regular_session_bar_close(timestamp_ms:i64)->bool{
 let Some(local)=eastern_datetime(timestamp_ms)else{return false};
 let Some(close)=close_minute(local.date())else{return false};
 let minute=local.hour()*60+local.minute();
 minute>=9*60+35&&minute<=close&&local.second()==0
}

/// Whether the requested interval overlaps at least one regular trading session.
pub(crate) fn contains_trading_session(from_ms:i64,to_ms:i64)->bool{
 if from_ms<=0||to_ms<=from_ms{return false}
 let(Some(first),Some(last))=(eastern_datetime(from_ms),eastern_datetime(to_ms))else{return false};
 let(mut date,last_date)=(first.date(),last.date());
 while date<=last_date{
  if let Some((open,close))=session_bounds(date){
   if let(Some(open_ms),Some(close_ms))=(local_to_utc(open),local_to_utc(close)){
    if from_ms<close_ms&&to_ms>=open_ms{return true}
   }
  }
  let Some(next)=date.succ_opt()else{break};date=next;
 }
 false
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn every_supported_year_has_embedded_holidays(){
  for year in FIRST_YEAR..=LAST_YEAR{assert!(HOLIDAYS.iter().any(|v|v.starts_with(&year.to_string())))}
 }
 #[test]fn eastern_dst_offset_changes(){
  let winter=NaiveDate::from_ymd_opt(2026,1,5).unwrap().and_hms_opt(15,0,0).unwrap().and_utc().timestamp_millis();
  let summer=NaiveDate::from_ymd_opt(2026,7,6).unwrap().and_hms_opt(14,0,0).unwrap().and_utc().timestamp_millis();
  assert_eq!(eastern_offset(winter),-5);assert_eq!(eastern_offset(summer),-4);
 }
 #[test]fn holidays_and_early_closes_are_applied(){
  let holiday=NaiveDate::from_ymd_opt(2025,12,25).unwrap().and_hms_opt(15,0,0).unwrap().and_utc().timestamp_millis();
  let early_close=NaiveDate::from_ymd_opt(2025,12,24).unwrap().and_hms_opt(18,0,0).unwrap().and_utc().timestamp_millis();
  assert!(!is_regular_session_bar_close(holiday));assert!(is_regular_session_bar_close(early_close));
 }
}
