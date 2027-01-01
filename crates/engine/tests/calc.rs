mod common;
use common::book;

fn check(cases: &[(&str, &str)]) {
    let mut b = book();
    let bad: Vec<String> = cases
        .iter()
        .filter_map(|(i, want)| {
            let got = b.typed(i);
            (got != *want).then(|| format!("{i:?}: got {got:?}, want {want:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn arithmetic() {
    check(&[
        ("5+3", "8"), ("0.1+0.2", "0.3"), ("2^10", "1024"), ("2^3^2", "512"), ("-2^2", "-4"), ("2^-1", "0.5"),
        ("(1+2)*3", "9"), ("7/2", "3.5"), ("1/3", "0.333333333333"), ("1,234.5 + 1", "1235.5"), ("10 × 3 ÷ 2", "15"),
        ("20%", "20%"), ("50 * 20%", "10"), ("10% of 50", "5"), ("100 + 10%", "100.1"), ("5% + 5%", "10%"),
        ("1/0", "#DIV/0!"), ("=5 > 3", "TRUE"), ("=\"a\" & 5", "a5"), ("1e3", "1000"), ("2*pi", "6.28318530718"),
        ("=0.1+0.2=0.3", "TRUE"), ("2**3", "8"), ("1e300*1e300", "#NUM!"), ("99999999999", "99999999999"),
        ("-0.0", "0"), ("5-5.0", "0"), ("=1.1-1.0", "0.1"), ("=-5%", "-5%"), ("=4 - -2", "6"),
    ]);
}

#[test]
fn plain_text_stays_text() {
    for t in [
        "Hotel", "4 nights", "Q1", "Q1 sales", "N/A", "2 in 1", "Total: 5", "hello (world)", "May", "Mar 2027", "Mar 12",
        "e", "pi", "cal", "A", "AB12", "3 top", "3 all", "foo(3)", "5 apples", "rock & roll", "a-b", "\"quoted\"", "-",
        "1.2.3", "10:30", "12 Main St", "don't", "=", "5 +", "(", "day", "in", "to", "USD", "SUM", "#1", "a@b.com", "€",
    ] {
        check(&[(t, t)]);
    }
    check(&[("'5+3", "5+3"), ("'=A1", "=A1"), ("TRUE", "TRUE")]);
}

#[test]
fn currency() {
    check(&[
        ("5 USD to AUD", "7.50 AUD"), ("5 usd in aud", "7.50 AUD"), ("$5 to AUD", "7.50 AUD"), ("$1,234.50", "1,234.50 USD"),
        ("10 EUR + 5 EUR", "15.00 EUR"), ("3 USD + 3 AUD", "5.00 USD"), ("210 AUD + 5", "215.00 AUD"), ("4 * 210 AUD", "840.00 AUD"),
        ("10 USD to JPY", "1,500 JPY"), ("5€ to USD", "5.56 USD"), ("1234567.891 USD", "1,234,567.89 USD"), ("-5 USD", "-5.00 USD"),
        ("5 USD to CHF", "#RATES"), ("5 USD to kg", "#UNIT!"), ("100 AUD / 4", "25.00 AUD"), ("100 AUD / 4 AUD", "25"),
        ("10 USD -> AUD", "15.00 AUD"), ("20% * 50 USD", "10.00 USD"), ("1 JPY to USD", "0.006667 USD"), ("-$5", "-5.00 USD"),
        ("1.005 USD", "1.01 USD"), ("60 USD/h * 2 h", "120.00 USD"), ("-0.001 USD * 0", "0.00 USD"),
    ]);
}

#[test]
fn units() {
    check(&[
        ("5kj to cal", "1.195 cal"), ("870 kJ to cal", "207.935 cal"), ("500 cal to kj", "2092 kJ"), ("1 kcal to cal", "1 cal"),
        ("5 km to mi", "3.1069 mi"), ("5 ft 3 in to cm", "160.02 cm"), ("5 in in cm", "12.7 cm"), ("5 ft in in", "60 in"),
        ("100 C to F", "212 °F"), ("32 F to C", "0 °C"), ("0 C to K", "273.15 K"), ("100 km/h to mph", "62.1371 mph"),
        ("10 km / 2 h", "5 km/h"), ("60 km/h * 30 min", "30 km"), ("3 m * 200 cm", "6 m²"), ("5 m2 to ft2", "53.8196 ft²"),
        ("5 m^2", "5 m²"), ("1 gal to L", "3.7854 L"), ("2 cups to ml", "473.1765 mL"), ("1 day", "1 day"), ("3 days to hours", "72 h"),
        ("1 kWh to MJ", "3.6 MJ"), ("1 GB to MB", "1000 MB"), ("100 mbps to gbps", "0.1 Gbps"), ("1 lb to g", "453.5924 g"),
        ("5 kg + 500 g", "5.5 kg"), ("5 kg + 3 m", "#UNIT!"), ("5 kg to m", "#UNIT!"), ("1 L / 1 m^3", "0.001"), ("2 MW to kW", "2000 kW"),
        ("2 mW to W", "0.002 W"), ("(2+3) kg", "5 kg"), ("1 acre to m2", "4046.8564 m²"), ("=SQRT(9 m^2)", "3 m"), ("5 KM to m", "5000 m"),
        ("=CONVERT(1, \"mi\", \"km\")", "1.6093 km"), ("1 m3 to L", "1000 L"), ("180 deg to rad", "3.1416 rad"), ("=SIN(30 deg)", "0.5"),
    ]);
}

#[test]
fn dates() {
    check(&[
        ("3/4/2027", "3/04/2027"), ("2027-04-03", "3/04/2027"), ("12 Mar 2027", "12/03/2027"), ("Mar 12, 2027", "12/03/2027"),
        ("12 Mar 2027 + 4 days", "16/03/2027"), ("3/4/2027 + 2 weeks", "17/04/2027"), ("2027-01-31 + 1 month", "28/02/2027"),
        ("2028-02-29 + 1 year", "28/02/2029"), ("2027-03-16 - 2027-03-12", "4 days"), ("31/12/2027 - 1/1/2027", "364 days"),
        ("31/2/2027", "31/2/2027"), ("=3/4/2027", "0.000370004933399"), ("=DATE(2027,13,1)", "1/01/2028"), ("=YEAR(2027-04-03)", "2027"),
        ("=WEEKDAY(2027-01-01)", "6"), ("=EOMONTH(2027-02-10,0)", "28/02/2027"), ("=DATEDIF(2020-05-20, 2027-05-19, \"Y\")", "6"),
        ("=NETWORKDAYS(2027-01-01, 2027-01-10)", "6"), ("2027-01-05 14:30", "5/01/2027 14:30"), ("=2027-04-03 > 2027-04-02", "TRUE"),
        ("=TODAY()-TODAY()", "0 days"), ("=DAYS(2027-03-01, 2027-02-01)", "28"), ("2027-01-05 + 36 h", "6/01/2027 12:00"),
        ("=MAX(2027-01-05, 2027-02-05)", "5/02/2027"),
    ]);
    // Slash dates are stored unambiguously.
    let mut b = book();
    b.set("A1", "3/4/2027 + 1 day");
    assert_eq!(b.input("A1"), "2027-04-03 + 1 day");
}

#[test]
fn functions() {
    let mut b = book();
    for (i, v) in ["10", "20", "30", "apple", "", "40 USD"].iter().enumerate() {
        b.set(&format!("A{}", i + 1), v);
    }
    for (i, v) in ["x", "y", "x", "z"].iter().enumerate() {
        b.set(&format!("B{}", i + 1), v);
    }
    let cases = [
        ("=SUM(A1:A3)", "60"), ("=sum(a1:a5)", "60"), ("=SUM(A:A)", "100.00 USD"), ("=AVERAGE(A1:A4)", "20"), ("=COUNT(A1:A6)", "4"),
        ("=COUNTA(A1:A6)", "5"), ("=COUNTBLANK(A1:A6)", "1"), ("=COUNTBLANK(D1:E10)", "20"), ("=MIN(A1:A3)", "10"), ("=MEDIAN(A1:A3)", "20"),
        ("=STDEV(A1:A3)", "10"), ("=IF(A1>5,\"big\",\"small\")", "big"), ("=IF(A6>35 USD,1,2)", "1"), ("=IFERROR(1/0,\"none\")", "none"),
        ("=IF(TRUE,1,1/0)", "1"), ("=AND(TRUE,A1=10)", "TRUE"), ("=SUMIF(A1:A3,\">=20\")", "50"), ("=SUMIF(B1:B3,\"x\",A1:A3)", "40"),
        ("=COUNTIF(A1:A4,\"app*\")", "1"), ("=AVERAGEIF(B1:B3,\"<>x\",A1:A3)", "20"), ("=ROUND(2.345,2)", "2.35"), ("=ROUND(1.005,2)", "1.01"),
        ("=ROUND(-2.5)", "-3"), ("=MOD(-3,5)", "2"), ("=MOD(7,2)", "1"), ("=VLOOKUP(20,A1:B3,2)", "y"), ("=XLOOKUP(\"y\",B1:B3,A1:A3)", "20"),
        ("=INDEX(A1:B3,2,2)", "y"), ("=MATCH(30,A1:A3)", "3"), ("=MATCH(25,A1:A3,1)", "2"), ("=LEFT(\"hello\",2)&RIGHT(\"abc\",1)", "hec"),
        ("=TEXTJOIN(\"-\",TRUE,B1:B3)", "x-y-x"), ("=LEN(\"naïve\")", "5"), ("=MID(\"hello\",2,3)", "ell"), ("=FIND(\"l\",\"hello\")", "3"),
        ("=NOPE(1)", "#NAME?"), ("=hello", "#NAME?"), ("=SUM(", "#ERROR!"), ("=IF(1)", "#ARGS!"), ("=SUM(A1:A3", "60"), ("=A1:A3", "#VALUE!"),
        ("=SUMPRODUCT(A1:A3,A1:A3)", "1400"), ("=SWITCH(A1,5,\"a\",10,\"b\",\"c\")", "b"), ("=IFS(A1>50,1,A1>5,2)", "2"), ("=FACT(5)", "120"),
        ("=ISBLANK(A5)", "TRUE"), ("=ROW(A3)", "3"), ("=SUBSTITUTE(\"aXa\",\"X\",\"b\")", "aba"), ("=LARGE(A1:A3,1)", "30"), ("=AVERAGE(D1:D5)", "#DIV/0!"),
        ("=CEILING(7.1)", "8"), ("=FLOOR(7.9,0.5)", "7.5"), ("=LOG(8,2)", "3"), ("=SQRT(-1)", "#NUM!"), ("=GCD(12,18)", "6"), ("=LCM(4,6)", "12"),
        ("=UPPER(\"a\")&PROPER(\"jo SMITH\")", "AJo Smith"), ("=VALUE(\"5 km\")", "5 km"), ("SUM(A1:A3)*2", "120"), ("=B1+1", "#VALUE!"),
        ("=PRODUCT(A1:A3)", "6000"), ("=NOT(A1=10)", "FALSE"), ("=1;2", "#ERROR!"), ("=ISERROR(1/0)", "TRUE"),
    ];
    let bad: Vec<String> = cases
        .iter()
        .filter_map(|(i, want)| {
            let got = b.typed(i);
            (got != *want).then(|| format!("{i:?}: got {got:?}, want {want:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn javascript() {
    let mut b = book();
    b.set("A1", "10");
    b.set("A2", "20");
    assert_eq!(b.typed("=JS(\"a * b + 1\", A1, A2)"), "201");
    assert_eq!(b.typed("=JS(\"args[0].flat().reduce((x,y)=>x+y)\", A1:A2)"), "30");
    assert_eq!(b.typed("=JS(\"{ let s=0; for (let i=0;i<5;i++) s+=i; return s }\")"), "10");
    assert_eq!(b.typed("=JS(\"1+1\")"), "2");
    assert_eq!(b.typed("=JS(\"a.getDate()\", 2027-04-03)"), "3");
    assert_eq!(b.typed("=JS(\"new Date(2027, 3, 3)\")"), "3/04/2027");
    assert_eq!(b.typed("=JS(\"nope.x\")"), "#JS!");
    assert_eq!(b.typed("=JS(\"{ while(true){} }\")"), "#JS!");
    assert_eq!(b.typed("=JS(\"'x'.repeat(1e9)\")"), "#JS!");
    assert_eq!(b.typed("=JS(\"typeof require + typeof fetch + typeof process\")"), "undefinedundefinedundefined");
    assert_eq!(b.typed("=JS(\"{ const f = () => { return 2 }; return f() }\")"), "2");
    assert_eq!(b.run("def tax(x) = x * 0.1"), "Defined tax(x)");
    assert_eq!(b.typed("tax(A2)"), "2");
    assert_eq!(b.typed("=TAX(50)"), "5");
    assert_eq!(b.run("def f(x) = { if (x > 5) { return 'big' } return 'small' }"), "Defined f(x)");
    assert_eq!(b.typed("=f(9)&f(1)"), "bigsmall");
    assert!(b.run("def bad(x) = x +").starts_with("ERR"));
    assert!(b.run("def sum(x) = x").starts_with("ERR"));
    b.run("undef tax");
    assert_eq!(b.typed("=TAX(50)"), "#NAME?");
}
