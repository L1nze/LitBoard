//! 为当前后台线程最近一份 PDF 记住已读页边界，仅保留字符数，不缓存原文、密钥或路径。
use super::Cursor;
use std::cell::RefCell;

const MAX_PAGES:usize=16_384;

#[derive(Default)]
struct Offsets {
    digest:String,
    positions:Vec<Cursor>,
}

thread_local! {
    static LAST:RefCell<Offsets>=RefCell::new(Offsets::default());
}

/// 按物理页或累计字符二分，重新打开文件后须先核对内容。
pub(super) fn resume(key:Option<&str>, page:Option<usize>, offset:usize)->Cursor {
    let Some(key)=key else {return Cursor::default();};
    LAST.with_borrow_mut(|cache| {
        if cache.digest!=key {
            cache.digest=key.to_owned();
            cache.positions.clear();
        }
        let end=cache.positions.partition_point(|c| page.map_or(c.offset<=offset,|p|c.page<=p));
        if end==0 {Cursor::default()} else {cache.positions[end-1]}
    })
}

/// 只追加连续完整页的边界，跳过未确认索引或 OCR。
pub(super) fn remember(key:Option<&str>, cursor:Cursor) {
    let Some(key)=key else {return;};
    if cursor.page>MAX_PAGES {return;}
    LAST.with_borrow_mut(|cache| {
        if cache.digest==key && cache.positions.len()+1==cursor.page {
            cache.positions.push(cursor);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 空白页、回退读取及文件内容变化都不能串游标。
    #[test]
    fn page_boundaries_are_scoped_to_real_bytes() {
        let key=Some("doc-one");
        resume(key,None,0);
        for (i,n) in [70,70,120].into_iter().enumerate() {
            remember(key,Cursor{page:i+1,in_page:0,offset:n,missing:usize::from(i>0)});
        }
        assert_eq!(resume(key,None,71).page,2);
        assert_eq!(resume(key,None,70).missing,1);
        assert_eq!(resume(key,Some(1),0).offset,70);
        assert_eq!(resume(key,Some(0),0).offset,0);
        assert_eq!(resume(None,None,130).offset,0);
        assert_eq!(resume(Some("doc-two"),None,130).offset,0);
        assert_eq!(resume(key,None,130).offset,0);
    }
}
